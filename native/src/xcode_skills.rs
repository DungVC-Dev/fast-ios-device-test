//! `fast-ios-device-test xcode-skills`: exports agent skills from a locally installed Xcode without
//! redistributing them.

use std::path::{Path, PathBuf};

use regex::Regex;

use crate::argv::Spec;
use crate::Result;

pub const RESOURCE_SUFFIX: &str = "Contents/PlugIns/IDEIntelligenceChat.framework/Versions/A/Resources";
pub const LIQUID_GLASS_DOCS: [&str; 4] = [
    "SwiftUI-Implementing-Liquid-Glass-Design.md",
    "UIKit-Implementing-Liquid-Glass-Design.md",
    "WidgetKit-Implementing-Liquid-Glass-Design.md",
    "AppKit-Implementing-Liquid-Glass-Design.md",
];
pub const MARKER: &str = ".xcode-skill-export.json";

const USAGE: &str = "usage: fast-ios-device-test xcode-skills [-h] [--skill SKILL | --docs {liquid-glass}] [--list] [--remove]
                                         [--destination DESTINATION]";

const HELP: &str = "usage: fast-ios-device-test xcode-skills [-h] [--skill SKILL | --docs {liquid-glass}] [--list] [--remove]
                                         [--destination DESTINATION]

Export agent skills from a locally installed Xcode without redistributing them.

options:
  -h, --help            show this help message and exit
  --skill SKILL         Xcode skill to export (default: app-resizability)
  --docs {liquid-glass}
                        Xcode docs to export
  --list                list exportable skills
  --remove              remove this exported skill
  --destination DESTINATION
                        agent skills directory (repeatable; defaults to Claude Code)
";

const SPEC: Spec = Spec {
    usage: USAGE,
    help: HELP,
    options: &[
        ("--skill", true),
        ("--docs", true),
        ("--list", false),
        ("--remove", false),
        ("--destination", true),
        ("--xcode", true),
    ],
};

fn quoted(text: &str) -> String {
    crate::simulator::proc::quoted(text)
}

fn resources(app: &Path) -> PathBuf {
    app.join(RESOURCE_SUFFIX)
}

/// The `.app` folder `path` is in, after `~` and links.
fn app_from_path(path: &Path) -> Option<PathBuf> {
    let path = crate::options::resolved(path);
    path.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_owned)
}

/// `xcode-select -p`, given five seconds.
fn selected_developer_dir() -> Option<PathBuf> {
    let mut child = std::process::Command::new("xcode-select")
        .arg("-p")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                std::io::Read::read_to_string(child.stdout.as_mut()?, &mut out).ok()?;
                let out = out.trim();
                return (status.success() && !out.is_empty()).then(|| PathBuf::from(out));
            }
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// The unique Xcode applications from explicit, selected and standard paths.
pub fn xcode_candidates(extra: &[PathBuf]) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = extra.to_vec();
    if let Ok(list) = std::env::var("FAST_IOS_XCODE_PATHS") {
        paths.extend(list.split(':').filter(|p| !p.is_empty()).map(PathBuf::from));
    }
    if let Ok(dir) = std::env::var("DEVELOPER_DIR")
        && !dir.is_empty()
    {
        paths.push(PathBuf::from(dir));
    }
    paths.extend(selected_developer_dir());
    let mut standard: Vec<PathBuf> = std::fs::read_dir("/Applications")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| {
            let n = n.to_string_lossy();
            n.starts_with("Xcode") && n.ends_with(".app")
        }))
        .collect();
    standard.sort();
    paths.extend(standard);

    let mut unique: Vec<PathBuf> = Vec::new();
    for path in paths {
        if let Some(app) = app_from_path(&path)
            && !unique.contains(&app)
            && resources(&app).is_dir()
        {
            unique.push(app);
        }
    }
    unique
}

pub fn xcode_version(app: &Path) -> String {
    let Ok(info) = plist::Value::from_file(app.join("Contents/Info.plist")) else { return "unknown".into() };
    let Some(info) = info.as_dictionary() else { return "unknown".into() };
    let text = |key: &str| match info.get(key) {
        Some(plist::Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(plist::Value::Integer(n)) => Some(n.to_string()),
        Some(plist::Value::Real(n)) => Some(n.to_string()),
        Some(plist::Value::Boolean(b)) => Some(if *b { "True" } else { "False" }.into()),
        _ => None,
    };
    text("CFBundleShortVersionString").or_else(|| text("DTXcode")).unwrap_or_else(|| "unknown".into())
}

fn version_key(app: &Path) -> (Vec<u64>, String) {
    let digits = Regex::new(r"\d+").expect("a pattern");
    let parts = digits.find_iter(&xcode_version(app)).map(|m| m.as_str().parse().unwrap_or(u64::MAX)).collect();
    (parts, app.file_name().unwrap_or_default().to_string_lossy().into_owned())
}

/// Python's `max` by the version: the first of the newest.
fn newest(candidates: Vec<PathBuf>) -> Option<PathBuf> {
    let mut best: Option<(PathBuf, (Vec<u64>, String))> = None;
    for app in candidates {
        let key = version_key(&app);
        if best.as_ref().is_none_or(|(_, k)| key > *k) {
            best = Some((app, key));
        }
    }
    best.map(|(app, _)| app)
}

fn frontmatter() -> Regex {
    Regex::new(r"(?s)\A(---\s*\n)(.*?)(\n---\s*\n)").expect("a pattern")
}

/// The templates in `app` that have an agent skill's frontmatter (a name and a description).
pub fn available_skills(app: &Path) -> Vec<String> {
    let (name, description) = (Regex::new(r"(?m)^name:\s*\S+").unwrap(), Regex::new(r"(?m)^description:\s*\S+").unwrap());
    let mut skills = Vec::new();
    for entry in std::fs::read_dir(resources(app)).into_iter().flatten().flatten() {
        let path = entry.path();
        let Some(stem) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".idechatprompttemplate")) else {
            continue;
        };
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let head: String = String::from_utf8_lossy(&bytes).chars().take(4096).collect();
        if let Some(m) = frontmatter().captures(&head)
            && name.is_match(&m[2])
            && description.is_match(&m[2])
        {
            skills.push(stem.to_owned());
        }
    }
    skills.sort();
    skills
}

fn template(app: &Path, skill: &str) -> PathBuf {
    resources(app).join(format!("{skill}.idechatprompttemplate"))
}

fn choose_from(candidates: Vec<PathBuf>, skill: Option<&str>) -> Result<PathBuf> {
    newest(candidates).ok_or_else(|| {
        let detail = skill.map_or(String::new(), |s| format!(" containing the {} skill", quoted(s)));
        format!("no Xcode installation{detail} was found")
    })
}

fn has_docs(app: &Path) -> bool {
    LIQUID_GLASS_DOCS.iter().all(|n| resources(app).join("AdditionalDocumentation").join(n).is_file())
}

fn docs_from(docs: &str, candidates: Vec<PathBuf>) -> Result<PathBuf> {
    if docs != "liquid-glass" {
        return Err(format!("unsupported Xcode documentation set: {}", quoted(docs)));
    }
    newest(candidates.into_iter().filter(|a| has_docs(a)).collect())
        .ok_or_else(|| "no Xcode installation containing all Liquid Glass documents was found".into())
}

pub fn exported_name(skill: &str) -> Result<String> {
    let mut chars = skill.chars();
    let valid = chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid {
        return Err(format!("invalid skill name: {}", quoted(skill)));
    }
    Ok(if skill.starts_with("apple-") { skill.to_owned() } else { format!("apple-{skill}") })
}

fn with_export_header(text: &str, header: &str, name: &str) -> Result<String> {
    let m = frontmatter().captures(text).ok_or("the Xcode template has no YAML frontmatter")?;
    let first = Regex::new(r"(?m)^name:\s*.*$").expect("a pattern");
    let front = first.replace(&m[2], regex::NoExpand(&format!("name: {name}")));
    let end = m.get(0).map_or(0, |g| g.end());
    Ok(format!("{}{front}{}\n> {header}\n\n{}", &m[1], &m[3], &text[end..]))
}

/// A JSON text as Python's `json.dumps` wrote it: ASCII only.
fn json_text(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn marker(kind: &str, value: &str, app: &Path) -> String {
    format!(
        "{{\n  {}: {},\n  \"xcode\": {},\n  \"version\": {}\n}}\n",
        json_text(kind),
        json_text(value),
        json_text(&app.to_string_lossy()),
        json_text(&xcode_version(app))
    )
}

fn header(app: &Path) -> String {
    format!("Exported from {} {} — Apple content, not redistributed", app.display(), xcode_version(app))
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| crate::cli::os_error(&e, path)
}

/// Fills a fresh folder beside `output`, then puts it in `output`'s place; a folder this did not export stays.
fn install(destination: &Path, output_name: &str, fill: impl FnOnce(&Path) -> Result<()>) -> Result<PathBuf> {
    std::fs::create_dir_all(destination).map_err(io(destination))?;
    let output = destination.join(output_name);
    let temporary = loop {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let path = destination.join(format!(".{output_name}-{}{nanos:x}", std::process::id()));
        match std::fs::create_dir(&path) {
            Ok(()) => break path,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io(&path)(e)),
        }
    };
    let done = fill(&temporary).and_then(|()| {
        if output.exists() || output.is_symlink() {
            if !output.join(MARKER).is_file() {
                return Err(format!("refusing to replace unmanaged skill folder: {}", output.display()));
            }
            std::fs::remove_dir_all(&output).map_err(io(&output))?;
        }
        std::fs::rename(&temporary, &output).map_err(io(&temporary))
    });
    match done {
        Ok(()) => Ok(output),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&temporary);
            Err(e)
        }
    }
}

pub fn render_skill(app: &Path, skill: &str, destination: &Path) -> Result<PathBuf> {
    let resources = resources(app);
    let template = template(app, skill);
    if !template.is_file() {
        return Err(format!("Xcode {} does not contain skill {}", xcode_version(app), quoted(skill)));
    }
    let prefix = format!("{skill}-ref-");
    let mut refs: Vec<(PathBuf, String, String)> = std::fs::read_dir(&resources)
        .map_err(io(&resources))?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let suffix = name.strip_prefix(&prefix)?.strip_suffix(".md.packaged")?.to_owned();
            Some((e.path(), name, suffix))
        })
        .collect();
    refs.sort();
    let output_name = exported_name(skill)?;
    let mut text = std::fs::read_to_string(&template).map_err(io(&template))?;
    for (_, name, suffix) in &refs {
        text = text.replace(name, &format!("references/{suffix}.md"));
    }
    let text = with_export_header(&text, &header(app), &output_name)?;
    install(destination, &output_name, |temporary| {
        let references = temporary.join("references");
        std::fs::create_dir(&references).map_err(io(&references))?;
        let skill_md = temporary.join("SKILL.md");
        std::fs::write(&skill_md, &text).map_err(io(&skill_md))?;
        for (path, _, suffix) in &refs {
            let target = references.join(format!("{suffix}.md"));
            let bytes = std::fs::read(path).map_err(io(path))?;
            std::fs::write(&target, bytes).map_err(io(&target))?;
        }
        let marker_path = temporary.join(MARKER);
        std::fs::write(&marker_path, marker("skill", skill, app)).map_err(io(&marker_path))
    })
}

/// Exports an Apple documentation set as a local-only standard Agent Skill.
pub fn render_docs(app: &Path, docs: &str, destination: &Path) -> Result<PathBuf> {
    if docs != "liquid-glass" {
        return Err(format!("unsupported Xcode documentation set: {}", quoted(docs)));
    }
    let source = resources(app).join("AdditionalDocumentation");
    let missing: Vec<&str> = LIQUID_GLASS_DOCS.iter().copied().filter(|n| !source.join(n).is_file()).collect();
    if !missing.is_empty() {
        return Err(format!("Xcode {} is missing {}", xcode_version(app), missing.join(", ")));
    }
    let output_name = "apple-liquid-glass";
    let header = header(app);
    let links: Vec<String> = LIQUID_GLASS_DOCS
        .iter()
        .map(|n| format!("- [{}](references/{n})", n.strip_suffix(".md").unwrap_or(n)))
        .collect();
    let skill_text = format!(
        "---\nname: {output_name}\ndescription: Use Apple's locally installed Xcode guidance when implementing or \
         reviewing Liquid Glass across SwiftUI, UIKit, WidgetKit, or AppKit.\n---\n\n> {header}\n\n\
         # Apple Liquid Glass guidance\n\n\
         Read the reference for the framework in use. These files remain local to this Mac.\n\n{}\n",
        links.join("\n")
    );
    install(destination, output_name, |temporary| {
        let references = temporary.join("references");
        std::fs::create_dir(&references).map_err(io(&references))?;
        let skill_md = temporary.join("SKILL.md");
        std::fs::write(&skill_md, &skill_text).map_err(io(&skill_md))?;
        for name in LIQUID_GLASS_DOCS {
            let from = source.join(name);
            let text = std::fs::read_to_string(&from).map_err(io(&from))?;
            let target = references.join(name);
            std::fs::write(&target, format!("> {header}\n\n{text}")).map_err(io(&target))?;
        }
        let marker_path = temporary.join(MARKER);
        std::fs::write(&marker_path, marker("docs", docs, app)).map_err(io(&marker_path))
    })
}

/// Removes the exported folder from each destination; a folder this did not export is refused.
pub fn remove_skill(skill: &str, destinations: &[PathBuf], output_name: Option<&str>) -> Result<Vec<PathBuf>> {
    let name = match output_name {
        Some(n) => n.to_owned(),
        None => exported_name(skill)?,
    };
    let mut removed = Vec::new();
    for destination in destinations {
        let output = crate::cli::expanded(&destination.to_string_lossy()).join(&name);
        if !output.exists() && !output.is_symlink() {
            continue;
        }
        if !output.join(MARKER).is_file() {
            return Err(format!("refusing to remove unmanaged skill folder: {}", output.display()));
        }
        std::fs::remove_dir_all(&output).map_err(io(&output))?;
        removed.push(output);
    }
    Ok(removed)
}

pub fn default_destination() -> PathBuf {
    crate::cli::expanded(&std::env::var("CLAUDE_SKILLS_DIR").unwrap_or_else(|_| "~/.claude/skills".into()))
}

pub fn main(args: &[String]) -> Result<i32> {
    run(args, &xcode_candidates)
}

/// The command, with the Xcode installations found by `find` (from the `--xcode` paths given).
fn run(args: &[String], find: &dyn Fn(&[PathBuf]) -> Vec<PathBuf>) -> Result<i32> {
    let o = match SPEC.parse(args) {
        Ok(o) => o,
        Err(code) => return Ok(code),
    };
    if !o.words.is_empty() {
        return Ok(SPEC.wrong(&format!("unrecognized arguments: {}", o.words.join(" "))));
    }
    if o.has("--skill") && o.has("--docs") {
        return Ok(SPEC.wrong("argument --docs: not allowed with argument --skill"));
    }
    if let Some(docs) = o.get("--docs")
        && docs != "liquid-glass"
    {
        return Ok(SPEC.wrong(&format!("argument --docs: invalid choice: {} (choose from 'liquid-glass')", quoted(docs))));
    }
    let mut destinations: Vec<PathBuf> = o.all("--destination").iter().map(PathBuf::from).collect();
    if destinations.is_empty() {
        destinations.push(default_destination());
    }
    let extra: Vec<PathBuf> = o.all("--xcode").iter().map(PathBuf::from).collect();
    let skill = o.get("--skill").unwrap_or("app-resizability");
    let docs = o.get("--docs");
    let done = (|| -> Result<()> {
        let output_name = match docs {
            Some(_) => "apple-liquid-glass".to_owned(),
            None => exported_name(skill)?,
        };
        if o.has("--remove") {
            for path in remove_skill(skill, &destinations, Some(&output_name))? {
                println!("removed: {}", path.display());
            }
            return Ok(());
        }
        let app = match docs {
            Some(docs) => docs_from(docs, find(&extra))?,
            None => {
                let wanted = (!o.has("--list")).then_some(skill);
                let mut candidates = find(&extra);
                if let Some(skill) = wanted {
                    candidates.retain(|app| template(app, skill).is_file());
                }
                choose_from(candidates, wanted)?
            }
        };
        if o.has("--list") {
            println!("Xcode {} ({})", xcode_version(&app), app.display());
            for name in available_skills(&app) {
                println!("{name}");
            }
            return Ok(());
        }
        for destination in &destinations {
            let destination = crate::cli::expanded(&destination.to_string_lossy());
            let output = match docs {
                Some(docs) => render_docs(&app, docs, &destination)?,
                None => render_skill(&app, skill, &destination)?,
            };
            println!("exported: {}", output.display());
        }
        Ok(())
    })();
    Ok(match done {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::Scratch;

    struct Fixture {
        root: Scratch,
        destination: PathBuf,
    }

    fn fixture() -> Fixture {
        let root = Scratch::new(&std::env::temp_dir(), "fast-ios-xcode-skills").unwrap();
        let root = Scratch(crate::options::resolved(&root.0));
        let destination = root.0.join("skills");
        Fixture { root, destination }
    }

    impl Fixture {
        fn xcode(&self, version: &str, skill: &str) -> PathBuf {
            let app = self.root.0.join(format!("Xcode {version}.app"));
            let resources = resources(&app);
            std::fs::create_dir_all(&resources).unwrap();
            let mut info = plist::Dictionary::new();
            info.insert("CFBundleShortVersionString".into(), plist::Value::String(version.into()));
            plist::Value::Dictionary(info).to_file_xml(app.join("Contents/Info.plist")).unwrap();
            std::fs::write(
                resources.join(format!("{skill}.idechatprompttemplate")),
                format!("---\nname: {skill}\ndescription: Fake local fixture.\n---\n\n# Fixture\n\nRead [idiom](references/idiom-task.md).\n"),
            )
            .unwrap();
            std::fs::write(resources.join(format!("{skill}-ref-idiom-task.md.packaged")), "# Fake reference\n").unwrap();
            app
        }

        fn docs(&self, app: &Path) {
            let docs = resources(app).join("AdditionalDocumentation");
            std::fs::create_dir(&docs).unwrap();
            for name in LIQUID_GLASS_DOCS {
                std::fs::write(docs.join(name), format!("# Apple fixture: {name}\n")).unwrap();
            }
        }

        fn args(&self, args: &[&str]) -> Vec<String> {
            let mut all: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            all.extend(["--destination".into(), self.destination.to_string_lossy().into_owned()]);
            all
        }
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn export_rewrites_name_and_copies_references() {
        let f = fixture();
        let app = f.xcode("27.1", "app-resizability");
        let output = render_skill(&app, "app-resizability", &f.destination).unwrap();
        let text = read(&output.join("SKILL.md"));
        assert!(text.contains("name: apple-app-resizability"));
        assert!(text.contains(&format!("Exported from {} 27.1 — Apple content, not redistributed", app.display())));
        assert!(text.contains("references/idiom-task.md"));
        assert_eq!(read(&output.join("references/idiom-task.md")), "# Fake reference\n");
        let marker = read(&output.join(MARKER));
        assert!(marker.starts_with("{\n  \"skill\": \"app-resizability\",\n  \"xcode\": "), "{marker}");
        assert!(marker.ends_with("\"version\": \"27.1\"\n}\n"), "{marker}");
    }

    #[test]
    fn export_is_idempotent_and_remove_only_deletes_managed_folder() {
        let f = fixture();
        let app = f.xcode("27.1", "app-resizability");
        let first = render_skill(&app, "app-resizability", &f.destination).unwrap();
        let second = render_skill(&app, "app-resizability", &f.destination).unwrap();
        assert_eq!(first, second);
        assert_eq!(std::fs::read_dir(&f.destination).unwrap().count(), 1, "no temporary folder is left");
        assert_eq!(remove_skill("app-resizability", std::slice::from_ref(&f.destination), None).unwrap(), vec![first.clone()]);
        assert!(!first.exists());
        std::fs::create_dir(f.destination.join("apple-app-resizability")).unwrap();
        let error = remove_skill("app-resizability", std::slice::from_ref(&f.destination), None).unwrap_err();
        assert!(error.contains("unmanaged"), "{error}");
        let error = render_skill(&app, "app-resizability", &f.destination).unwrap_err();
        assert!(error.contains("refusing to replace unmanaged"), "{error}");
        assert_eq!(std::fs::read_dir(&f.destination).unwrap().count(), 1, "the failed export left nothing");
    }

    #[test]
    fn newest_xcode_containing_the_skill_wins() {
        let f = fixture();
        let old = f.xcode("27.1", "app-resizability");
        let new = f.xcode("27.2", "app-resizability");
        let other = f.xcode("28.0", "swiftui-specialist");
        let mut candidates = vec![old, new.clone(), other];
        candidates.retain(|a| template(a, "app-resizability").is_file());
        assert_eq!(choose_from(candidates, Some("app-resizability")).unwrap(), new);
        assert_eq!(
            choose_from(Vec::new(), Some("x")).unwrap_err(),
            "no Xcode installation containing the 'x' skill was found"
        );
    }

    #[test]
    fn xcode_paths_are_found_from_inside_the_app() {
        let f = fixture();
        let app = f.xcode("27.1", "app-resizability");
        let inside = app.join("Contents/Developer");
        std::fs::create_dir_all(&inside).unwrap();
        let found = xcode_candidates(&[inside, app.clone(), f.root.0.join("nothing.app")]);
        assert_eq!(found.first(), Some(&app));
        assert_eq!(found.iter().filter(|a| **a == app).count(), 1);
    }

    #[test]
    fn list_reports_only_templates_with_agent_skill_frontmatter() {
        let f = fixture();
        let app = f.xcode("27.1", "app-resizability");
        std::fs::write(resources(&app).join("internal.idechatprompttemplate"), "internal prompt").unwrap();
        std::fs::write(
            resources(&app).join("swiftui-specialist.idechatprompttemplate"),
            "---\nname: swiftui-specialist\ndescription: Fixture.\n---\n",
        )
        .unwrap();
        assert_eq!(available_skills(&app), ["app-resizability", "swiftui-specialist"]);
        let one = app.clone();
        assert_eq!(run(&f.args(&["--list"]), &move |_| vec![one.clone()]).unwrap(), 0);
    }

    #[test]
    fn default_destination_and_names() {
        // SAFETY: tests that read CLAUDE_SKILLS_DIR read it only here.
        unsafe { std::env::set_var("CLAUDE_SKILLS_DIR", "/tmp/fast-ios-skills-test") };
        assert_eq!(default_destination(), PathBuf::from("/tmp/fast-ios-skills-test"));
        assert_eq!(exported_name("apple-x").unwrap(), "apple-x");
        assert_eq!(exported_name("x-1").unwrap(), "apple-x-1");
        assert_eq!(exported_name("../x").unwrap_err(), "invalid skill name: '../x'");
        assert_eq!(json_text("é\"\n"), "\"\\u00e9\\\"\\n\"");
        let error = with_export_header("no frontmatter", "h", "n").unwrap_err();
        assert_eq!(error, "the Xcode template has no YAML frontmatter");
    }

    #[test]
    fn liquid_glass_docs_export_as_local_skill() {
        let f = fixture();
        let app = f.xcode("27.1", "app-resizability");
        f.docs(&app);
        let output = render_docs(&app, "liquid-glass", &f.destination).unwrap();
        assert_eq!(output.file_name().unwrap(), "apple-liquid-glass");
        let skill = read(&output.join("SKILL.md"));
        assert!(skill.contains("name: apple-liquid-glass"));
        assert!(skill.contains("Apple content, not redistributed"));
        assert!(skill.contains("- [SwiftUI-Implementing-Liquid-Glass-Design](references/SwiftUI-Implementing-Liquid-Glass-Design.md)"));
        for name in LIQUID_GLASS_DOCS {
            assert!(read(&output.join("references").join(name)).contains("Apple content, not redistributed"));
        }
        assert!(read(&output.join(MARKER)).contains("\"docs\": \"liquid-glass\""));
    }

    #[test]
    fn docs_cli_selects_newest_complete_xcode_and_can_remove() {
        let f = fixture();
        let old = f.xcode("27.1", "app-resizability");
        f.docs(&old);
        let newer = f.xcode("27.2", "app-resizability");
        f.docs(&newer);
        let incomplete = f.xcode("28.0", "app-resizability");
        let all = vec![old, newer.clone(), incomplete];
        assert_eq!(docs_from("liquid-glass", all.clone()).unwrap(), newer);
        let found = move |_: &[PathBuf]| all.clone();
        assert_eq!(run(&f.args(&["--docs", "liquid-glass"]), &found).unwrap(), 0);
        let output = f.destination.join("apple-liquid-glass");
        assert!(output.is_dir());
        assert!(read(&output.join(MARKER)).contains("27.2"));
        assert_eq!(run(&f.args(&["--docs", "liquid-glass", "--remove"]), &found).unwrap(), 0);
        assert!(!output.exists());
        assert_eq!(run(&f.args(&["--docs", "liquid-glass", "--skill", "x"]), &found).unwrap(), 2);
        assert_eq!(run(&f.args(&["--docs", "other"]), &found).unwrap(), 2);
        assert_eq!(run(&f.args(&["--skill", "missing"]), &found).unwrap(), 1);
    }
}
