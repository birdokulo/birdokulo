// SPDX-License-Identifier: AGPL-3.0-or-later
//! `birdo` – Esperanto for bird – the short alias of `birdokulo`: the same command line (src/cli.rs).

#[path = "../cli.rs"]
mod cli;

fn main() -> kernoid_runtime::error::Result<()> {
    cli::main()
}
