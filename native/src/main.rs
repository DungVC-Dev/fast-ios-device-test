//! `fast-ios-device-test`: one program for every launcher. The name it is called by picks the engine
//! (fastSimulatorTest, fastUITest, fastDeviceTest, fastCarPlayTest, fastUIReview, fastUIMap, fastEvidenceSheet,
//! fastUIClean, fastUIReport); `fast-ios-device-test <launcher> args…` does the same, and
//! `fast-ios-device-test tools install|update [axe|baguette|all] [--root <dir>]` manages the pinned tools.

mod amplitude;
mod argv;
mod auto_update;
mod carplay;
mod clean;
mod cli;
mod evidence;
mod guard;
mod media;
mod options;
mod package;
mod pyjson;
mod report;
mod review;
mod runner;
mod screen;
mod simulator;
mod tools;
mod uimap;
mod update;
mod unit_test;
mod xcode_skills;

pub type Result<T> = std::result::Result<T, String>;

const USAGE: &str = "usage: fast-ios-device-test <launcher> [args…]
launchers: fastSimulatorTest fastUITest fastDeviceTest fastCarPlayTest fastUIReview fastUIMap fastEvidenceSheet fastUIClean fastUIReport
       fast-ios-device-test tools install|update [axe|baguette|all] [--root <dir>] [--no-install] [--force]
       fast-ios-device-test update-check --status [root] | --refresh | --tool-status <axe|baguette> <tools.json> <binary>
       fast-ios-device-test auto-update on [root] | off | status | --run [root]
       fast-ios-device-test xcode-skills [--list|--skill <name>|--docs liquid-glass] [--remove] [--destination <dir>]…
       fast-ios-device-test package-marketplaces [--out-dir <dir>]
       fast-ios-device-test fastUnitTest <scope…> [options] (experimental)
       fast-ios-device-test amplitude plan|static|key|run|device|match [args…]   (/testAmplitude)";

type Engine = fn(&[String]) -> Result<i32>;

/// The engine a launcher's name runs.
fn engine(name: &str) -> Option<Engine> {
    Some(match name {
        "fastSimulatorTest" | "fastUITest" => simulator::main,
        "fastDeviceTest" => runner::main,
        "fastCarPlayTest" => carplay::main,
        "fastUIReview" => review::main,
        "fastUIMap" => uimap::main,
        "fastEvidenceSheet" => evidence::run,
        "fastUIClean" => clean::main,
        "fastUIReport" => report::main,
        "tools" => tools::main,
        "update-check" => update::main,
        "auto-update" => auto_update::main,
        "xcode-skills" => xcode_skills::main,
        "package-marketplaces" => package::main,
        "fastUnitTest" => unit_test::main,
        "amplitude" => amplitude::main,
        _ => return None,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let called = args.first().map(|a| a.rsplit('/').next().unwrap_or(a).to_owned()).unwrap_or_default();
    let (run, rest) = match engine(&called) {
        Some(run) => (run, &args[1..]),
        None => match args.get(1).and_then(|a| engine(a)) {
            Some(run) => (run, &args[2..]),
            None => {
                eprintln!("{USAGE}");
                std::process::exit(2);
            }
        },
    };
    let launcher = if engine(&called).is_some() { called.clone() } else { args[1].clone() };
    cli::set_launcher(&launcher);
    // A test run holds the shared runtime lock, so the daily updater never replaces files under it.
    let engine_run = matches!(launcher.as_str(), "fastSimulatorTest" | "fastUITest" | "fastDeviceTest" | "fastCarPlayTest");
    let lock = engine_run.then(update::runtime_lock);
    let code = run(rest).unwrap_or_else(|e| {
        eprintln!("FAIL error={e}");
        1
    });
    if matches!(launcher.as_str(), "fastSimulatorTest" | "fastUITest" | "fastDeviceTest") && !update::is_quiet() {
        update::print_notice();
    }
    drop(lock);
    std::process::exit(code);
}

/// Waits for `work`.
pub fn block_on<T>(work: impl Future<Output = T>) -> T {
    tokio::runtime::Runtime::new().expect("a tokio runtime").block_on(work)
}
