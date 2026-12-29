use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use rusty_cli::commands::{
    CargoOptions, CheckOptions, InitOptions, PortOptions, exec_cargo, exec_check, exec_init,
    exec_port,
};

#[derive(Parser)]
#[command(
    name = "rusty",
    version,
    about = "Check, port, build, and run React + TypeScript web apps as native Rust apps"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Analyze a React + TypeScript project and print a portability report
    Check {
        /// Path to the React + TypeScript project directory
        input: PathBuf,
        /// Output PortabilityReport as pretty JSON
        #[arg(long)]
        json: bool,
        /// Exit non-zero if any warnings are emitted
        #[arg(long)]
        strict: bool,
    },
    /// Port a React + TypeScript project to a standalone native Rust crate
    Port {
        /// Path to the React + TypeScript project directory
        input: PathBuf,
        /// Output directory for the generated Rust project
        #[arg(short, long)]
        output: PathBuf,
        /// Path to a local rusty-runtime crate
        #[arg(long)]
        runtime_path: Option<PathBuf>,
        /// Window width in logical pixels
        #[arg(long, default_value_t = 1100)]
        width: u32,
        /// Window height in logical pixels
        #[arg(long, default_value_t = 760)]
        height: u32,
        /// Write serialized AppIR JSON to this file
        #[arg(long)]
        dump_ir: Option<PathBuf>,
    },
    /// Port a React + TypeScript project and run `cargo build`
    Build {
        /// Path to the React + TypeScript project directory
        input: PathBuf,
        /// Output directory for the generated Rust project
        #[arg(short, long)]
        output: PathBuf,
        /// Build artifacts in release mode
        #[arg(long)]
        release: bool,
        /// Run Cargo without accessing the network
        #[arg(long)]
        offline: bool,
        /// Path to a local rusty-runtime crate
        #[arg(long)]
        runtime_path: Option<PathBuf>,
        /// Window width in logical pixels
        #[arg(long, default_value_t = 1100)]
        width: u32,
        /// Window height in logical pixels
        #[arg(long, default_value_t = 760)]
        height: u32,
    },
    /// Port a React + TypeScript project and run `cargo run`
    Run {
        /// Path to the React + TypeScript project directory
        input: PathBuf,
        /// Output directory for the generated Rust project
        #[arg(short, long)]
        output: PathBuf,
        /// Run artifacts in release mode
        #[arg(long)]
        release: bool,
        /// Run Cargo without accessing the network
        #[arg(long)]
        offline: bool,
        /// Path to a local rusty-runtime crate
        #[arg(long)]
        runtime_path: Option<PathBuf>,
        /// Window width in logical pixels
        #[arg(long, default_value_t = 1100)]
        width: u32,
        /// Window height in logical pixels
        #[arg(long, default_value_t = 760)]
        height: u32,
    },
    /// Scaffold a starter React + TypeScript + Tailwind + React Router app
    Init {
        /// Target directory for the starter app
        dir: PathBuf,
        /// Package name override (defaults to directory name)
        #[arg(long)]
        name: Option<String>,
    },
}

fn main() -> ExitCode {
    match dispatch() {
        Ok(failed) => {
            if failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn dispatch() -> anyhow::Result<bool> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Check {
            input,
            json,
            strict,
        } => exec_check(&CheckOptions {
            input,
            json,
            strict,
        }),
        Commands::Port {
            input,
            output,
            runtime_path,
            width,
            height,
            dump_ir,
        } => {
            exec_port(&PortOptions {
                input,
                output,
                runtime_path,
                width,
                height,
                dump_ir,
            })?;
            Ok(false)
        }
        Commands::Build {
            input,
            output,
            release,
            offline,
            runtime_path,
            width,
            height,
        } => {
            exec_cargo(
                "build",
                &CargoOptions {
                    input,
                    output,
                    release,
                    offline,
                    runtime_path,
                    width,
                    height,
                },
            )?;
            Ok(false)
        }
        Commands::Run {
            input,
            output,
            release,
            offline,
            runtime_path,
            width,
            height,
        } => {
            exec_cargo(
                "run",
                &CargoOptions {
                    input,
                    output,
                    release,
                    offline,
                    runtime_path,
                    width,
                    height,
                },
            )?;
            Ok(false)
        }
        Commands::Init { dir, name } => {
            exec_init(&InitOptions { dir, name })?;
            Ok(false)
        }
    }
}
