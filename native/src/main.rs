//! `fast-ios-device-test`: one program for every launcher. The name it is called by picks the engine
//! (fastSimulatorTest, fastUITest, fastDeviceTest, fastCarPlayTest, fastUIReview, fastUIMap, fastEvidenceSheet,
//! fastUIClean, fastUIReport); `fast-ios-device-test <launcher> args…` does the same, and
//! `fast-ios-device-test tools install|update [axe|baguette|all] [--root <dir>]` manages the pinned tools.

mod carplay;
mod clean;
mod cli;
mod evidence;
mod guard;
mod media;
mod options;
mod pyjson;
mod report;
mod review;
mod runner;
mod screen;
mod simulator;
mod tools;
mod uimap;

pub type Result<T> = std::result::Result<T, String>;

const USAGE: &str = "usage: fast-ios-device-test <launcher> [args…]
launchers: fastSimulatorTest fastUITest fastDeviceTest fastCarPlayTest fastUIReview fastUIMap fastEvidenceSheet fastUIClean fastUIReport
       fast-ios-device-test tools install|update [axe|baguette|all] [--root <dir>] [--no-install] [--force]";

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
    let code = run(rest).unwrap_or_else(|e| {
        eprintln!("FAIL error={e}");
        1
    });
    std::process::exit(code);
}

/// Waits for `work`.
pub fn block_on<T>(work: impl Future<Output = T>) -> T {
    tokio::runtime::Runtime::new().expect("a tokio runtime").block_on(work)
}
