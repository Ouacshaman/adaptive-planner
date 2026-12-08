use std::process::ExitCode;

fn main() -> ExitCode {
    let code = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(planner::run_cli());
    ExitCode::from(code)
}
