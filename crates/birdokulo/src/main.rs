// SPDX-License-Identifier: AGPL-3.0-or-later
//! `birdokulo`, the command line (src/cli.rs).

mod cli;

fn main() -> anyhow::Result<()> {
    cli::main()
}
