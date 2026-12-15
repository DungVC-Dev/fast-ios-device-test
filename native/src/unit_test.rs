//! `fastUnitTest` (experimental, not installed): resolves a requested screen or flow to the narrowest XCTest suite
//! or method in the project's test sources, then hands over to scripts/fast_device_test.sh, which reuses cached
//! builds on the physical iPhone.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::argv::Spec;

const USAGE: &str = "usage: fastUnitTest [-h] [--only-testing ONLY_TESTING] [--all-tests] [--hot] [--project PROJECT]
                    [--scheme SCHEME] [--configuration CONFIGURATION] [--device DEVICE] [--cache CACHE]
                    [--force-build] [--build-only] [--allow-package-resolution] [--list-devices] [--dry-run]
                    [--verbose]
                    [scope ...]";

const HELP: &str = "usage: fastUnitTest [-h] [--only-testing ONLY_TESTING] [--all-tests] [--hot] [--project PROJECT]
                    [--scheme SCHEME] [--configuration CONFIGURATION] [--device DEVICE] [--cache CACHE]
                    [--force-build] [--build-only] [--allow-package-resolution] [--list-devices] [--dry-run]
                    [--verbose]
                    [scope ...]

Resolve a requested screen/flow to narrow iOS tests and reuse cached builds.

positional arguments:
  scope                 Natural-language scope or XCTest identifier

options:
  -h, --help            show this help message and exit
  --only-testing ONLY_TESTING
  --all-tests
  --hot                 Skip fingerprinting and reuse cached products
  --project PROJECT
  --scheme SCHEME
  --configuration CONFIGURATION
  --device DEVICE       Omit to use the single connected iPhone
  --cache CACHE
  --force-build
  --build-only
  --allow-package-resolution
  --list-devices
  --dry-run
  --verbose
";

/// The flags passed on to the runner as they are, in this order.
const PASSED_ON: [&str; 6] = ["--force-build", "--build-only", "--allow-package-resolution", "--list-devices", "--dry-run", "--verbose"];

const SPEC: Spec = Spec {
    usage: USAGE,
    help: HELP,
    options: &[
        ("--only-testing", true),
        ("--all-tests", false),
        ("--hot", false),
        ("--project", true),
        ("--scheme", true),
        ("--configuration", true),
        ("--device", true),
        ("--cache", true),
        ("--force-build", false),
        ("--build-only", false),
        ("--allow-package-resolution", false),
        ("--list-devices", false),
        ("--dry-run", false),
        ("--verbose", false),
    ],
};

const GENERIC_WORDS: [&str; 13] = ["a", "app", "behavior", "button", "chuc", "di", "flow", "giup", "man", "screen", "test", "tests", "toi"];

/// The environment: the process's, then the project's `.fast-ios.env` for what it does not set.
#[derive(Default)]
pub struct Env {
    process: HashMap<String, String>,
    /// Values from `.fast-ios.env` the process did not have; the runner gets them too.
    pub added: Vec<(String, String)>,
}

impl Env {
    fn from_process() -> Self {
        Env { process: std::env::vars().collect(), added: Vec::new() }
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.process.get(key).or_else(|| self.added.iter().find(|(k, _)| k == key).map(|(_, v)| v)).map(String::as_str)
    }

    /// `os.environ.get(key)`, empty counted as not there (Python's `or`).
    fn some(&self, key: &str) -> Option<&str> {
        self.get(key).filter(|v| !v.is_empty())
    }

    /// Per-project defaults (scheme, configuration, device) live next to the project, so nothing machine-specific
    /// is in the program.
    fn load_project_env(&mut self, project_root: &Path) {
        let Ok(text) = std::fs::read_to_string(project_root.join(".fast-ios.env")) else { return };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let key = key.trim();
            if self.get(key).is_none() {
                self.added.push((key.to_owned(), value.trim().trim_matches('"').to_owned()));
            }
        }
    }
}

fn discover_project(start: &Path) -> Option<PathBuf> {
    for folder in start.ancestors() {
        for suffix in [".xcworkspace", ".xcodeproj"] {
            let mut found: Vec<PathBuf> = std::fs::read_dir(folder)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(suffix)))
                .collect();
            found.sort();
            if let Some(first) = found.into_iter().next() {
                return Some(first);
            }
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub identifier: String,
    pub suite: String,
    pub method: Option<String>,
    pub search_text: String,
}

/// A letter with a mark as its plain ASCII letter, as NFKD then dropping what is not ASCII did; else nothing.
fn plain(c: char) -> Option<char> {
    const FOLDS: [(char, &str); 40] = [
        ('a', "àáâãäåāăąǎȁȃạảấầẩẫậắằẳẵặ"),
        ('A', "ÀÁÂÃÄÅĀĂĄǍȀȂẠẢẤẦẨẪẬẮẰẲẴẶ"),
        ('c', "çćĉċč"),
        ('C', "ÇĆĈĊČ"),
        ('d', "ď"),
        ('D', "Ď"),
        ('e', "èéêëēĕėęěȅȇẹẻẽếềểễệ"),
        ('E', "ÈÉÊËĒĔĖĘĚȄȆẸẺẼẾỀỂỄỆ"),
        ('g', "ĝğġģǧ"),
        ('G', "ĜĞĠĢǦ"),
        ('h', "ĥ"),
        ('H', "Ĥ"),
        ('i', "ìíîïĩīĭįǐȉȋỉị"),
        ('I', "ÌÍÎÏĨĪĬĮİǏȈȊỈỊ"),
        ('j', "ĵ"),
        ('J', "Ĵ"),
        ('k', "ķǩ"),
        ('K', "ĶǨ"),
        ('l', "ĺļľ"),
        ('L', "ĹĻĽ"),
        ('n', "ñńņňǹ"),
        ('N', "ÑŃŅŇǸ"),
        ('o', "òóôõöōŏőơǒȍȏọỏốồổỗộớờởỡợ"),
        ('O', "ÒÓÔÕÖŌŎŐƠǑȌȎỌỎỐỒỔỖỘỚỜỞỠỢ"),
        ('r', "ŕŗřȑȓ"),
        ('R', "ŔŖŘȐȒ"),
        ('s', "śŝşšș"),
        ('S', "ŚŜŞŠȘ"),
        ('t', "ţťț"),
        ('T', "ŢŤȚ"),
        ('u', "ùúûüũūŭůűųưǔȕȗụủứừửữự"),
        ('U', "ÙÚÛÜŨŪŬŮŰŲƯǓȔȖỤỦỨỪỬỮỰ"),
        ('w', "ŵẁẃẅ"),
        ('W', "ŴẀẂẄ"),
        ('y', "ýÿŷỳỵỷỹ"),
        ('Y', "ÝŶŸỲỴỶỸ"),
        ('z', "źżž"),
        ('Z', "ŹŻŽ"),
        ('n', "\u{2099}"),
        ('i', "\u{2071}"),
    ];
    if c.is_ascii() {
        return Some(c);
    }
    FOLDS.iter().find(|(_, marked)| marked.contains(c)).map(|(base, _)| *base)
}

/// Words split at a lower-to-upper case change, marks dropped, lower case, letters and digits only.
pub fn normalize(value: &str) -> String {
    let mut spaced = String::new();
    let mut previous: Option<char> = None;
    for c in value.chars() {
        if c.is_ascii_uppercase() && previous.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit()) {
            spaced.push(' ');
        }
        spaced.push(c);
        previous = Some(c);
    }
    let ascii: String = spaced.chars().filter_map(plain).collect::<String>().to_lowercase();
    ascii.split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit())).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

pub fn meaningful_words(value: &str) -> Vec<String> {
    normalize(value).split(' ').filter(|w| !w.is_empty() && !GENERIC_WORDS.contains(w)).map(str::to_owned).collect()
}

/// The `.swift` files under `dir`, in name order, without following links to folders.
fn swift_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            found.extend(swift_files(&path));
        } else if path.extension().is_some_and(|e| e == "swift") {
            found.push(path);
        }
    }
    found
}

/// Unique in the order first seen.
fn unique(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = Vec::new();
    for item in items {
        if !seen.contains(&item) {
            seen.push(item);
        }
    }
    seen
}

pub fn discover_candidates(project_root: &Path) -> Vec<Candidate> {
    let types = Regex::new(r"\b(?:final\s+)?(?:struct|class|enum)\s+([A-Za-z_][A-Za-z0-9_]*Tests)\b").expect("a pattern");
    let methods_pattern = Regex::new(r"\bfunc\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(").expect("a pattern");
    let mut roots: Vec<PathBuf> = std::fs::read_dir(project_root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().ends_with("Tests")) && p.is_dir())
        .collect();
    roots.sort();
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut put = |candidate: Candidate| match candidates.iter_mut().find(|c| c.identifier == candidate.identifier) {
        Some(old) => *old = candidate,
        None => candidates.push(candidate),
    };
    for root in roots {
        let target = root.file_name().unwrap_or_default().to_string_lossy().into_owned();
        for path in swift_files(&root) {
            let Ok(source) = std::fs::read_to_string(&path) else { continue };
            let relative = path.strip_prefix(project_root).unwrap_or(&path).to_string_lossy().into_owned();
            let mut suites: Vec<String> = types.captures_iter(&source).map(|c| c[1].to_owned()).collect();
            let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            if suites.is_empty() && stem.ends_with("Tests") {
                suites.push(stem);
            }
            let methods = unique(methods_pattern.captures_iter(&source).map(|c| c[1].to_owned()));
            for suite in unique(suites) {
                let suite_identifier = format!("{target}/{suite}");
                put(Candidate {
                    identifier: suite_identifier.clone(),
                    suite: suite.clone(),
                    method: None,
                    search_text: normalize(&format!("{relative} {suite}")),
                });
                for method in &methods {
                    put(Candidate {
                        identifier: format!("{suite_identifier}/{method}"),
                        suite: suite.clone(),
                        method: Some(method.clone()),
                        search_text: normalize(&format!("{relative} {suite} {method}")),
                    });
                }
            }
        }
    }
    candidates
}

/// difflib's `SequenceMatcher(None, a, b).ratio()`.
pub fn ratio(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let total = a.len() + b.len();
    if total == 0 {
        return 1.0;
    }
    2.0 * matched(&a, &b, (0, a.len()), (0, b.len())) as f64 / total as f64
}

/// The characters of difflib's matching blocks: the longest common block (earliest in `a`, then in `b`), then the
/// same on each side of it.
fn matched(a: &[char], b: &[char], (alo, ahi): (usize, usize), (blo, bhi): (usize, usize)) -> usize {
    let (mut besti, mut bestj, mut best) = (alo, blo, 0);
    let mut lengths = vec![0usize; b.len() + 1];
    for i in alo..ahi {
        let mut next = vec![0usize; b.len() + 1];
        for j in blo..bhi {
            if a[i] == b[j] {
                let k = if j > blo { lengths[j - 1] } else { 0 } + 1;
                next[j] = k;
                if k > best {
                    (besti, bestj, best) = (i + 1 - k, j + 1 - k, k);
                }
            }
        }
        lengths = next;
    }
    if best == 0 {
        return 0;
    }
    best + matched(a, b, (alo, besti), (blo, bestj)) + matched(a, b, (besti + best, ahi), (bestj + best, bhi))
}

fn near(word: &str, other: &str) -> bool {
    word.contains(other) || other.contains(word)
}

pub fn candidate_score(query: &str, candidate: &Candidate) -> f64 {
    let words = meaningful_words(query);
    if words.is_empty() {
        return 0.0;
    }
    let query_set: std::collections::HashSet<&str> = words.iter().map(String::as_str).collect();
    let candidate_words: std::collections::HashSet<&str> = candidate.search_text.split(' ').filter(|w| !w.is_empty()).collect();
    let suite_words_owned = meaningful_words(&candidate.suite);
    let suite_words: std::collections::HashSet<&str> = suite_words_owned.iter().map(String::as_str).collect();
    let mut score = 0.0;
    for word in &words {
        if candidate_words.contains(word.as_str()) {
            score += 10.0;
            continue;
        }
        if candidate_words.iter().any(|c| near(word, c)) {
            score += 5.0;
            continue;
        }
        let similarity = candidate_words.iter().map(|c| ratio(word, c)).fold(0.0, f64::max);
        if similarity >= 0.72 {
            score += similarity * 3.0;
        }
    }
    let normalized_query = words.join(" ");
    if !normalized_query.is_empty() && candidate.search_text.contains(&normalized_query) {
        score += 20.0;
    }
    if words.iter().all(|w| candidate_words.iter().any(|c| near(w, c))) {
        score += 10.0;
    }
    if !suite_words.is_empty() && suite_words.is_subset(&query_set) {
        score += 30.0;
    } else if !query_set.is_empty() && query_set.is_subset(&suite_words) {
        score += 25.0;
    }
    if let Some(method) = &candidate.method {
        let method_words = meaningful_words(method);
        let hit = method_words.iter().any(|w| query_set.contains(w.as_str()) && !suite_words.contains(w.as_str()));
        score += if hit { 6.0 } else { -1.0 };
    }
    score
}

pub fn resolve_scope(query: &str, project_root: &Path) -> Result<String, String> {
    let compact = query.trim();
    let identifier = Regex::new(r"^[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+){1,2}$").expect("a pattern");
    if identifier.is_match(compact) {
        return Ok(compact.to_owned());
    }
    let candidates = discover_candidates(project_root);
    if candidates.is_empty() {
        return Err(format!("no test sources found under {}", project_root.display()));
    }
    let mut ranked: Vec<(f64, &Candidate)> = candidates.iter().map(|c| (candidate_score(query, c), c)).collect();
    ranked.sort_by(|(s, a), (t, b)| {
        t.partial_cmp(s)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.method.is_some().cmp(&b.method.is_some()))
            .then(a.identifier.cmp(&b.identifier))
    });
    let (best_score, best) = ranked[0];
    let mut alternatives: Vec<(f64, &Candidate)> = Vec::new();
    for (score, candidate) in &ranked {
        if alternatives.iter().any(|(_, c)| c.suite == candidate.suite) {
            continue;
        }
        alternatives.push((*score, candidate));
        if alternatives.len() == 5 {
            break;
        }
    }
    if best_score < 10.0 {
        let suggestions: Vec<String> = alternatives.iter().map(|(_, c)| format!("  {}", c.identifier)).collect();
        return Err(format!("no confident test match for '{query}'. Closest suites:\n{}", suggestions.join("\n")));
    }
    if let Some((second_score, second)) = alternatives.get(1)
        && *second_score >= best_score - 1.0
        && second.suite != best.suite
    {
        let suggestions: Vec<String> =
            alternatives.iter().take(3).map(|(s, c)| format!("  {} (score {s:.1})", c.identifier)).collect();
        return Err(format!("ambiguous test scope '{query}':\n{}", suggestions.join("\n")));
    }
    Ok(best.identifier.clone())
}

/// The runner's command line and the identifiers it was narrowed to; the error is the message after `error: `.
pub fn command(o: &crate::argv::Parsed, env: &mut Env, cwd: &Path, runner: &Path) -> Result<(Vec<String>, Vec<String>), String> {
    let default_project = env.some("FAST_TEST_PROJECT").or(env.some("FAST_IOS_PROJECT")).map(str::to_owned);
    let default_scheme = env.some("FAST_TEST_SCHEME").or(env.some("FAST_IOS_SCHEME")).map(str::to_owned);
    let default_configuration = env
        .get("FAST_TEST_CONFIGURATION")
        .or(env.get("FAST_IOS_CONFIGURATION"))
        .unwrap_or("Debug")
        .to_owned();
    let default_device = env.some("FAST_TEST_DEVICE").or(env.some("FAST_IOS_DEVICE_ID")).unwrap_or("").to_owned();

    let project = match o.get("--project").filter(|p| !p.is_empty()).map(str::to_owned).or(default_project) {
        Some(p) => PathBuf::from(p),
        None => discover_project(cwd).ok_or("no .xcodeproj/.xcworkspace found; pass --project or set FAST_TEST_PROJECT")?,
    };
    let project = crate::options::resolved(&project);
    let project_root = project.parent().unwrap_or(Path::new("/")).to_owned();
    env.load_project_env(&project_root);
    let scheme = o
        .get("--scheme")
        .map(str::to_owned)
        .or(default_scheme)
        .filter(|s| !s.is_empty())
        .or(env.some("FAST_TEST_SCHEME").map(str::to_owned))
        .ok_or("pass --scheme, set FAST_TEST_SCHEME, or add it to .fast-ios.env")?;
    let mut configuration = o.get("--configuration").map_or(default_configuration, str::to_owned);
    if configuration == "Debug" {
        configuration = env.get("FAST_TEST_CONFIGURATION").unwrap_or("Debug").to_owned();
    }
    let device = Some(o.get("--device").map_or(default_device, str::to_owned))
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| env.get("FAST_TEST_DEVICE").unwrap_or("").to_owned());

    let mut identifiers: Vec<String> = o.all("--only-testing").to_vec();
    if !o.words.is_empty() {
        identifiers.push(resolve_scope(&o.words.join(" "), &project_root)?);
    }
    let all_tests = o.has("--all-tests");
    if all_tests && !identifiers.is_empty() {
        return Err("do not combine --all-tests with a targeted scope".into());
    }
    if !all_tests && identifiers.is_empty() && !o.has("--list-devices") {
        return Err("provide a screen/flow/test scope, or use --all-tests explicitly".into());
    }

    let mut command: Vec<String> = vec![
        runner.to_string_lossy().into_owned(),
        "--project".into(),
        project.to_string_lossy().into_owned(),
        "--scheme".into(),
        scheme,
        "--configuration".into(),
        configuration,
    ];
    if !device.is_empty() {
        command.extend(["--device".into(), device]);
    }
    if o.has("--hot") {
        command.push("--reuse-build".into());
    }
    if let Some(cache) = o.get("--cache") {
        command.extend(["--cache".into(), crate::cli::expanded(cache).to_string_lossy().into_owned()]);
    }
    for flag in PASSED_ON {
        if o.has(flag) {
            command.push(flag.into());
        }
    }
    for identifier in &identifiers {
        command.extend(["--only-testing".into(), identifier.clone()]);
    }
    Ok((command, identifiers))
}

/// scripts/fast_device_test.sh in the package this program came with, or in the clone it runs from.
fn runner() -> PathBuf {
    let root = crate::cli::package().or_else(|_| crate::package::repo_root()).unwrap_or_default();
    root.join("scripts/fast_device_test.sh")
}

pub fn main(args: &[String]) -> crate::Result<i32> {
    let o = match SPEC.parse(args) {
        Ok(o) => o,
        Err(code) => return Ok(code),
    };
    let mut env = Env::from_process();
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let (command, identifiers) = match command(&o, &mut env, &cwd, &runner()) {
        Ok(found) => found,
        Err(e) => {
            eprintln!("error: {e}");
            return Ok(2);
        }
    };
    if !identifiers.is_empty() {
        println!("Scope: {}", identifiers.join(", "));
    }
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let error = std::os::unix::process::CommandExt::exec(
        std::process::Command::new(&command[0]).args(&command[1..]).envs(env.added.iter().map(|(k, v)| (k, v))),
    );
    Err(crate::cli::os_error(&error, Path::new(&command[0])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::Scratch;

    fn project() -> Scratch {
        let dir = Scratch::new(&std::env::temp_dir(), "fast-ios-unit-test").unwrap();
        let root = &dir.0;
        std::fs::create_dir_all(root.join("App.xcodeproj")).unwrap();
        std::fs::create_dir_all(root.join("AppTests/Login")).unwrap();
        std::fs::create_dir_all(root.join("AppUITests")).unwrap();
        std::fs::write(
            root.join("AppTests/Login/LoginFeatureTests.swift"),
            "final class LoginFeatureTests: XCTestCase {\n  func testWrongPasswordShowsError() {}\n  func testRememberMe() {}\n}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("AppTests/SettingsTests.swift"),
            "struct SettingsTests {\n  @Test func darkModeToggle() async {}\n}\n",
        )
        .unwrap();
        std::fs::write(root.join("AppUITests/OnboardingTests.swift"), "// no type here\nfunc testSwipe() {}\n").unwrap();
        dir
    }

    fn parsed(args: &[&str]) -> crate::argv::Parsed {
        SPEC.parse(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn words_are_normalized_as_python_did() {
        assert_eq!(normalize("LoginFeatureTests/testWrongPassword"), "login feature tests test wrong password");
        assert_eq!(normalize("Màn hình Đăng nhập"), "man hinh ang nhap");
        assert_eq!(normalize("iPhone2FA"), "i phone2 fa");
        assert_eq!(meaningful_words("Test the login screen"), ["the", "login"]);
        assert!((ratio("abcd", "bcde") - 0.75).abs() < 1e-9);
        assert!((ratio("password", "passwrod") - 0.875).abs() < 1e-9);
        assert_eq!(ratio("", ""), 1.0);
    }

    #[test]
    fn candidates_come_from_test_sources() {
        let dir = project();
        let ids: Vec<String> = discover_candidates(&dir.0).into_iter().map(|c| c.identifier).collect();
        assert_eq!(
            ids,
            [
                "AppTests/LoginFeatureTests",
                "AppTests/LoginFeatureTests/testWrongPasswordShowsError",
                "AppTests/LoginFeatureTests/testRememberMe",
                "AppTests/SettingsTests",
                "AppTests/SettingsTests/darkModeToggle",
                "AppUITests/OnboardingTests",
                "AppUITests/OnboardingTests/testSwipe",
            ]
        );
    }

    #[test]
    fn a_scope_resolves_to_the_narrowest_confident_test() {
        let dir = project();
        let resolve = |q: &str| resolve_scope(q, &dir.0);
        assert_eq!(resolve(" AppTests/SettingsTests ").unwrap(), "AppTests/SettingsTests");
        assert_eq!(resolve("login screen").unwrap(), "AppTests/LoginFeatureTests");
        assert_eq!(resolve("login wrong password").unwrap(), "AppTests/LoginFeatureTests/testWrongPasswordShowsError");
        assert_eq!(resolve("settings dark mode").unwrap(), "AppTests/SettingsTests/darkModeToggle");
        let error = resolve("payment checkout").unwrap_err();
        assert!(error.starts_with("no confident test match for 'payment checkout'. Closest suites:\n  "), "{error}");
        let empty = Scratch::new(&std::env::temp_dir(), "fast-ios-unit-empty").unwrap();
        assert!(resolve_scope("x", &empty.0).unwrap_err().starts_with("no test sources found under "));
    }

    #[test]
    fn the_runner_command_is_built_from_options_env_and_project_env() {
        let dir = project();
        std::fs::write(dir.0.join(".fast-ios.env"), "# defaults\nFAST_TEST_SCHEME=\"App\"\nFAST_TEST_DEVICE=Phone\nnot a pair\n").unwrap();
        let runner = Path::new("/r/fast_device_test.sh");
        let mut env = Env::default();
        let (line, ids) = command(&parsed(&["login", "screen", "--hot", "--dry-run", "--verbose", "--cache", "~/c"]), &mut env, &dir.0, runner).unwrap();
        let project = crate::options::resolved(&dir.0.join("App.xcodeproj")).to_string_lossy().into_owned();
        let home = crate::cli::home().join("c").to_string_lossy().into_owned();
        assert_eq!(ids, ["AppTests/LoginFeatureTests"]);
        assert_eq!(
            line,
            [
                "/r/fast_device_test.sh", "--project", &project, "--scheme", "App", "--configuration", "Debug", "--device", "Phone",
                "--reuse-build", "--cache", &home, "--dry-run", "--verbose", "--only-testing", "AppTests/LoginFeatureTests",
            ]
        );
        assert_eq!(env.added, [("FAST_TEST_SCHEME".to_owned(), "App".to_owned()), ("FAST_TEST_DEVICE".to_owned(), "Phone".to_owned())]);

        let mut env = Env::default();
        let error = command(&parsed(&["--all-tests", "--only-testing", "A/B"]), &mut env, &dir.0, runner).unwrap_err();
        assert_eq!(error, "do not combine --all-tests with a targeted scope");
        let error = command(&parsed(&[]), &mut Env::default(), &dir.0, runner).unwrap_err();
        assert_eq!(error, "provide a screen/flow/test scope, or use --all-tests explicitly");
        let (listed, _) = command(&parsed(&["--list-devices", "--scheme", "S", "--device", "D"]), &mut Env::default(), &dir.0, runner).unwrap();
        assert_eq!(&listed[4..], ["S", "--configuration", "Debug", "--device", "D", "--list-devices"]);

        std::fs::remove_file(dir.0.join(".fast-ios.env")).unwrap();
        let error = command(&parsed(&["--all-tests"]), &mut Env::default(), &dir.0, runner).unwrap_err();
        assert_eq!(error, "pass --scheme, set FAST_TEST_SCHEME, or add it to .fast-ios.env");
        let none = Scratch::new(&std::env::temp_dir(), "fast-ios-unit-none").unwrap();
        let error = command(&parsed(&["--all-tests"]), &mut Env::default(), &none.0, runner).unwrap_err();
        assert!(error.starts_with("no .xcodeproj/.xcworkspace found") || error.starts_with("pass --scheme"), "{error}");
    }
}
