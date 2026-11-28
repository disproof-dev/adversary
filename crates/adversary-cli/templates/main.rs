mod adapter;

fn main() -> std::process::ExitCode {
    adversary_core::cli::run::<adapter::Target>()
}