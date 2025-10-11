use anyhow::Result;
use clap::Parser;

use cmd::meta::{Kubie, SubCommand};
use settings::Settings;
use skim::prelude::SkimOptionsBuilder;

mod cmd;
mod ioutil;
mod kubeconfig;
mod kubectl;
mod session;
mod settings;
mod shell;
mod state;
mod vars;

fn main() -> Result<()> {
    let mut settings = Settings::load()?;

    let skim_options = {
        let mut options = SkimOptionsBuilder::default();

        options.no_multi(true);

        options.color(settings.fzf.color.take());

        if settings.fzf.ignore_case {
            options.case(skim::CaseMatching::Ignore);
        };

        if !settings.fzf.mouse {
            options.no_mouse(true);
        };

        if settings.fzf.reverse {
            options.reverse(true);
        }

        if settings.fzf.info_hidden {
            options.no_info(true);
        }

        if let Some(prompt) = settings.fzf.prompt.take() {
            options.prompt(prompt);
        }

        options.build().unwrap()
    };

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
        Some(SubCommand::Lint) => {
            cmd::lint::lint(&settings)?;
        }
        Some(SubCommand::Edit { context_name }) => {
            cmd::edit::edit_context(&settings, &skim_options, context_name)?;
        }
        Some(SubCommand::EditConfig) => {
            cmd::edit::edit_config(&settings)?;
        }
        #[cfg(feature = "update")]
        Some(SubCommand::Update) => {
            cmd::update::update()?;
        }
        Some(SubCommand::Delete { context_name }) => {
            cmd::delete::delete_context(&settings, &skim_options, context_name)?;
        }
        None => {
            cmd::default::default(&settings, &skim_options, kubie.default_args)?;
        }
    }

    Ok(())
}
