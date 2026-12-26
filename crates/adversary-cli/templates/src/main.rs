mod adapter;

fn main() -> std::process::ExitCode {
    adversary_cli::runner::run::<adapter::Target>()
}