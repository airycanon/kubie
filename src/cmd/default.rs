use anyhow::Result;
use skim::SkimOptions;

use crate::cmd::meta::DefaultArgs;
use crate::settings::Settings;

/// Handle default command when no subcommand is specified.
/// This function routes to either context or namespace switching based on the provided arguments.
pub fn default(settings: &Settings, args: DefaultArgs) -> Result<()> {
    match (&args.context_name, &args.namespace_name) {
        // kubie <context> or kubie <context> -n <namespace>
        (Some(_), _) => super::context::context(
            settings,
            args.context_name,
            args.namespace_name,
            args.kubeconfigs,
            args.recursive,
            args.global,
        ),
        // kubie -n <namespace> (switch namespace only)
        (None, Some(_)) => super::namespace::namespace(
            settings,
            args.namespace_name,
            args.recursive,
            args.unset,
        ),
        // kubie (no arguments, show interactive selector)
        (None, None) => super::context::context(
            settings,
            None,
            None,
            args.kubeconfigs,
            args.recursive,
            args.global,
        ),
    }
}
