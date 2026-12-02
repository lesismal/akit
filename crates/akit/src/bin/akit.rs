#![forbid(unsafe_code)]
//! The `akit` command: akit's command line ([`akit::main`]) with akit's own modules and
//! packages, those of the features it is built with.

fn main() -> std::process::ExitCode {
    akit::main(akit::VERSION, akit::standard())
}
