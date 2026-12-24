use anyhow::Result;
use clap::Parser;

use cmd::meta::{Kubie, SubCommand};
use settings::Settings;

mod cmd;
mod ioutil;
mod kubeconfig;
mod kubectl;
mod selector;
mod session;
mod settings;
mod shell;
mod state;
mod vars;

fn main() -> Result<()> {
    let settings = Settings::load()?;

    let kubie = Kubie::parse();

    match kubie.command {
        Some(SubCommand::Info(info)) => {
            cmd::info::info(info)?;
        }
        Some(SubCommand::Export {
            context_name,
            namespace_name,
        }) => {
            cmd::export::export(&settings, context_name, namespace_name)?;
        }
        Some(SubCommand::Import(cmd)) => {
            cmd::import::import(&settings, cmd)?;
        }
        Some(SubCommand::Lint) => {
            cmd::lint::lint(&settings)?;
        }
        Some(SubCommand::Edit { context_name }) => {
            cmd::edit::edit_context(&settings, context_name)?;
        }
        Some(SubCommand::EditConfig) => {
            cmd::edit::edit_config(&settings)?;
        }
        #[cfg(feature = "update")]
        Some(SubCommand::Update) => {
            cmd::update::update()?;
        }
        Some(SubCommand::Delete { context_name }) => {
            cmd::delete::delete_context(&settings, context_name)?;
        }
        Some(SubCommand::GenerateCompletion(cmd)) => {
            cmd::meta::generate_completion(cmd);
        }
        None => {
            cmd::default::default(&settings, kubie.default_args)?;
        }
    }

    Ok(())
}
