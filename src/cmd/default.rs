use anyhow::Result;
use skim::SkimOptions;

use crate::cmd::meta::DefaultArgs;
use crate::settings::Settings;

/// Handle default command when no subcommand is specified.
/// This function routes to either context or namespace switching based on the provided arguments.
pub fn default(settings: &Settings, skim_options: &SkimOptions, args: DefaultArgs) -> Result<()> {
    match (&args.context_name, &args.namespace_name) {
        // kubie <context> or kubie <context> -n <namespace>
        (Some(_), _) => super::context::context(
            settings,
            skim_options,
            args.context_name,
            args.namespace_name,
            args.kubeconfigs,
            args.recursive,
            args.global,
        ),
        // kubie -n <namespace> (switch namespace only)
        (None, Some(_)) => super::namespace::namespace(
            settings,
            skim_options,
            args.namespace_name,
            args.recursive,
            args.unset,
        ),
        // kubie (no arguments, show interactive selector)
        (None, None) => super::context::context(
            settings,
            skim_options,
            None,
            None,
            args.kubeconfigs,
            args.recursive,
            args.global,
        ),
    }
}
