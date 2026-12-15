//! `fast-ios-device-test package-marketplaces`: clean provider packages (Codex, Antigravity, Gemini CLI) from the
//! shared plugin source, as ZIPs under build/plugin-packages/.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::argv::Spec;
use crate::Result;

const USAGE: &str = "usage: fast-ios-device-test package-marketplaces [-h] [--out-dir OUT_DIR]";

const HELP: &str = "usage: fast-ios-device-test package-marketplaces [-h] [--out-dir OUT_DIR]

Build clean provider packages from the shared plugin source.

options:
  -h, --help         show this help message and exit
  --out-dir OUT_DIR  directory for clean staging folders and provider ZIPs
";

const SPEC: Spec = Spec { usage: USAGE, help: HELP, options: &[("--out-dir", true)] };

/// Claude-only skills: their runner ships with the npm package and install.sh, not with the marketplace packages,
/// so a copy there could not run.
const CLAUDE_ONLY_SKILLS: [&str; 1] = ["amplitude-tracking-test"];

/// The repository: a folder with package.json and native/, above this program or the current folder.
pub fn repo_root() -> Result<PathBuf> {
    let is_root = |d: &Path| d.join("package.json").is_file() && d.join("native").is_dir();
    let me = std::env::current_exe().and_then(std::fs::canonicalize).ok();
    let here = std::env::current_dir().ok().map(|d| crate::options::resolved(&d));
    for start in [me.as_deref().and_then(Path::parent), here.as_deref()].into_iter().flatten() {
        if let Some(found) = start.ancestors().find(|d| is_root(d)) {
            return Ok(found.to_owned());
        }
    }
    Err("the fast-ios-device-test repository was not found: run this inside a clone".into())
}

pub fn read_version(root: &Path) -> Result<String> {
    let package = crate::cli::read_json(&root.join("package.json"))?;
    package["version"].as_str().map(str::to_owned).ok_or_else(|| "package.json has no version".into())
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| crate::cli::os_error(&e, path)
}

/// `shutil.copy2`: the bytes, the permissions and the modification time.
fn copy_file(from: &Path, to: &Path) -> Result<()> {
    std::fs::copy(from, to).map_err(io(from))?;
    if let Ok(modified) = std::fs::metadata(from).and_then(|m| m.modified()) {
        let _ = std::fs::File::options().write(true).open(to).and_then(|f| f.set_modified(modified));
    }
    Ok(())
}

/// `shutil.copytree` (links followed), leaving out the names `skip` gives for a folder.
fn copy_tree(from: &Path, to: &Path, skip: &dyn Fn(&Path, &str) -> bool) -> Result<()> {
    std::fs::create_dir_all(to).map_err(io(to))?;
    let mut entries: Vec<_> = std::fs::read_dir(from).map_err(io(from))?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if skip(from, &name) {
            continue;
        }
        let (source, target) = (entry.path(), to.join(&name));
        if source.is_dir() {
            copy_tree(&source, &target, skip)?;
        } else {
            copy_file(&source, &target)?;
        }
    }
    Ok(())
}

fn copy_shared(root: &Path, destination: &Path) -> Result<()> {
    let skills = root.join("skills");
    copy_tree(&skills, &destination.join("skills"), &|folder, name| folder == skills && CLAUDE_ONLY_SKILLS.contains(&name))?;
    copy_tree(&root.join("assets"), &destination.join("assets"), &|_, _| false)
}

/// Every file under `dir`, in the order Python sorts paths (part by part); a link is refused.
fn files(source: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut folders = vec![source.to_owned()];
    while let Some(dir) = folders.pop() {
        for entry in std::fs::read_dir(&dir).map_err(io(&dir))?.flatten() {
            let path = entry.path();
            let kind = entry.file_type().map_err(io(&path))?;
            if kind.is_symlink() {
                return Err(format!("refusing symlink in marketplace package: {}", path.display()));
            }
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                found.push(path.strip_prefix(source).unwrap_or(&path).to_owned());
            }
        }
    }
    found.sort_by(|a, b| a.components().cmp(b.components()));
    Ok(found)
}

/// A modification time as a ZIP's date (UTC).
fn zip_time(path: &Path) -> zip::DateTime {
    let seconds = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as u16;
    let (hour, minute, second) = ((rest / 3600) as u8, (rest / 60 % 60) as u8, (rest % 60) as u8);
    zip::DateTime::from_date_and_time(year.max(1980), month, day, hour, minute, second).unwrap_or_default()
}

/// The files under `source` in a ZIP: deflated, mode 0644, no folder entries.
pub fn write_zip(source: &Path, archive: &Path) -> Result<()> {
    let files = files(source)?;
    let file = std::fs::File::create(archive).map_err(io(archive))?;
    let mut zip = zip::ZipWriter::new(file);
    for relative in files {
        let path = source.join(&relative);
        let name: Vec<String> = relative.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o644)
            .last_modified_time(zip_time(&path));
        let bytes = std::fs::read(&path).map_err(io(&path))?;
        zip.start_file(name.join("/"), options).map_err(|e| format!("{}: {e}", archive.display()))?;
        zip.write_all(&bytes).map_err(io(archive))?;
    }
    zip.finish().map_err(|e| format!("{}: {e}", archive.display()))?;
    Ok(())
}

/// Builds the staging folders and the ZIPs in `out_dir` (emptied first): the archives, in order.
pub fn build(root: &Path, out_dir: &Path) -> Result<Vec<PathBuf>> {
    let version = read_version(root)?;
    let stage = out_dir.join("stage");
    if out_dir.exists() {
        std::fs::remove_dir_all(out_dir).map_err(io(out_dir))?;
    }
    std::fs::create_dir_all(&stage).map_err(io(&stage))?;
    let providers: [(&str, &[(&str, &str)]); 3] = [
        ("codex", &[("plugin.json", "plugin.json")]),
        (
            "antigravity",
            &[(".antigravity-plugin/plugin.json", "plugin.json"), (".antigravity-plugin/README.md", "README.md")],
        ),
        (
            "gemini-cli",
            &[
                ("gemini-extension.json", "gemini-extension.json"),
                ("GEMINI_EXTENSION.md", "GEMINI_EXTENSION.md"),
                (".antigravity-plugin/README.md", "README.md"),
            ],
        ),
    ];
    for (provider, extra) in providers {
        let folder = stage.join(provider);
        std::fs::create_dir(&folder).map_err(io(&folder))?;
        copy_shared(root, &folder)?;
        for (from, to) in extra {
            copy_file(&root.join(from), &folder.join(to))?;
        }
    }
    let mut archives = Vec::new();
    for (provider, _) in providers {
        let archive = out_dir.join(format!("fast-ios-device-test-{provider}-{version}.zip"));
        write_zip(&stage.join(provider), &archive)?;
        archives.push(archive);
    }
    Ok(archives)
}

pub fn main(args: &[String]) -> Result<i32> {
    let o = match SPEC.parse(args) {
        Ok(o) => o,
        Err(code) => return Ok(code),
    };
    if !o.words.is_empty() {
        return Ok(SPEC.wrong(&format!("unrecognized arguments: {}", o.words.join(" "))));
    }
    let root = repo_root()?;
    let out = o.get("--out-dir").map_or_else(|| root.join("build/plugin-packages"), |d| crate::options::resolved(Path::new(d)));
    for archive in build(&root, &out)? {
        println!("{}", archive.display());
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::Scratch;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_owned()
    }

    fn names(archive: &Path) -> Vec<String> {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(archive).unwrap()).unwrap();
        (0..zip.len()).map(|i| zip.by_index(i).unwrap().name().to_owned()).collect()
    }

    fn read(path: PathBuf) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn builds_clean_provider_packages() {
        let temporary = Scratch::new(&std::env::temp_dir(), "fast-ios-package").unwrap();
        let out = temporary.0.join("packages");
        let archives = build(&root(), &out).unwrap();
        assert_eq!(archives.len(), 3);
        let version = read_version(&root()).unwrap();
        for (provider, manifest) in [("codex", "plugin.json"), ("antigravity", "plugin.json"), ("gemini-cli", "gemini-extension.json")] {
            let archive = out.join(format!("fast-ios-device-test-{provider}-{version}.zip"));
            let names = names(&archive);
            for wanted in [
                manifest,
                "skills/fast-ios-device-test/SKILL.md",
                "skills/fast-ios-device-test-setup/SKILL.md",
                "skills/iphone-duo-swiftui/SKILL.md",
                "skills/iphone-duo-swiftui/scripts/duo-sim.sh",
                "assets/fast-ios-device-test.png",
            ] {
                assert!(names.iter().any(|n| n == wanted), "{provider}: {wanted}");
            }
            for unwanted in ["skills/apple-app-resizability/", "skills/amplitude-tracking-test/", ".agents/", ".claude-plugin/"] {
                assert!(!names.iter().any(|n| n.starts_with(unwanted)), "{provider}: {unwanted}");
            }
            assert!(!names.iter().any(|n| n.ends_with(".py")), "{provider} has no Python");
            let mut sorted = names.clone();
            sorted.sort_by(|a, b| a.split('/').cmp(b.split('/')));
            assert_eq!(names, sorted);
            let mut zip = zip::ZipArchive::new(std::fs::File::open(&archive).unwrap()).unwrap();
            let entry = zip.by_name(manifest).unwrap();
            assert_eq!(entry.unix_mode(), Some(0o100644));
            assert_eq!(entry.compression(), zip::CompressionMethod::Deflated);
        }
        let stage = out.join("stage");
        let manifest: serde_json::Value = serde_json::from_str(&read(stage.join("antigravity/plugin.json"))).unwrap();
        assert_eq!(manifest["version"], version.as_str());
        assert!(manifest["description"].as_str().unwrap().contains("iPhone Duo"));
        let readme = read(stage.join("antigravity/README.md"));
        assert!(readme.contains("\"type\":\"duo\"") && readme.contains("--duo-pose"));
        let gemini: serde_json::Value = serde_json::from_str(&read(stage.join("gemini-cli/gemini-extension.json"))).unwrap();
        assert!(gemini["description"].as_str().unwrap().contains("iPhone Duo"));
        let context = read(stage.join("gemini-cli/GEMINI_EXTENSION.md"));
        assert!(context.contains("\"type\":\"duo\"") && context.contains("--duo-pose"));
    }

    #[test]
    fn a_link_is_refused_and_times_are_dates() {
        let temporary = Scratch::new(&std::env::temp_dir(), "fast-ios-package-link").unwrap();
        let source = temporary.0.join("source");
        std::fs::create_dir(&source).unwrap();
        std::os::unix::fs::symlink("/etc/hosts", source.join("hosts")).unwrap();
        let error = write_zip(&source, &temporary.0.join("a.zip")).unwrap_err();
        assert!(error.starts_with("refusing symlink in marketplace package: "), "{error}");
        let file = temporary.0.join("dated");
        std::fs::write(&file, "x").unwrap();
        let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(when).unwrap();
        let date = zip_time(&file);
        assert_eq!((date.year(), date.month(), date.day(), date.hour(), date.minute()), (2023, 11, 14, 22, 13));
    }
}
