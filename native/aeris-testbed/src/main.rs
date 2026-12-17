//! Aeris Testbed: a small native app with ordinary controls, used by the automation tests.
//!
//! Every change a person (or Aeris) makes is printed on stdout as one JSON line, so the tests
//! check what really happened in the app instead of trusting the accessibility tree they test.
//! Password contents are never printed, only their length.

#[cfg(windows)]
mod app;

fn main() {
    #[cfg(windows)]
    std::process::exit(app::run(std::env::args().skip(1).collect()));
    #[cfg(not(windows))]
    {
        eprintln!("aeris-testbed runs on Windows only");
        std::process::exit(2);
    }
}
