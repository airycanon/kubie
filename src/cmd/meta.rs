use clap::{CommandFactory, Parser};
use clap_complete::{generate, Shell};

#[derive(Debug, Parser)]
#[clap(version)]
pub struct Kubie {
    #[clap(flatten)]
    pub default_args: DefaultArgs,

    #[clap(subcommand)]
    pub command: Option<SubCommand>,
}

#[derive(Debug, Parser)]
pub struct DefaultArgs {
    /// Specify in which namespace of the context the shell is spawned.
    #[clap(short = 'n', long = "namespace")]
    pub namespace_name: Option<String>,

    /// Specify files from which to load contexts instead of using the installed ones.
    #[clap(short = 'f', long = "kubeconfig")]
    pub kubeconfigs: Vec<String>,

    /// Enter the context by spawning a new recursive shell.
    #[clap(short = 'r', long = "recursive")]
    pub recursive: bool,

    /// Update the global kubeconfig instead of spawning a shell.
    #[clap(short = 'g', long = "global")]
    pub global: bool,

    /// Unsets the namespace in the currently active context.
    #[clap(short = 'u', long = "unset")]
    pub unset: bool,

    /// Name of the context to enter. Use '-' to switch back to the previous context.
    #[clap(value_name = "CONTEXT")]
    pub context_name: Option<String>,
}

#[derive(Debug, Parser)]
pub enum SubCommand {

    /// View info about the current kubie shell, such as the context name and the
    /// current namespace.
    #[clap(name = "info")]
    Info(KubieInfo),

    /// Prints the path to an isolated configuration file for a context and namespace.
    #[clap(name = "export")]
    Export {
        /// Name of the context to export.
        context_name: String,
        /// Name of the namespace in the context. This is mandatory to avoid potential errors.
        namespace_name: String,
    },

    /// Check the Kubernetes config files for issues.
    #[clap(name = "lint")]
    Lint,

    /// Edit the given context.
    #[clap(name = "edit")]
    Edit {
        /// Name of the context to edit.
        context_name: Option<String>,
    },

    /// Edit kubie's config file.
    #[clap(name = "edit-config")]
    EditConfig,

    /// Check for a Kubie update and replace Kubie's binary if needed.
    /// This function can ask for sudo-mode.
    #[clap(name = "update")]
    #[cfg(feature = "update")]
    Update,

    /// Delete a context. Automatic garbage collection will be performed.
    /// Dangling users and clusters will be removed.
    #[clap(name = "delete")]
    Delete {
        /// Name of the context to edit.
        context_name: Option<String>,
    },

    /// Generate a completion script. Enable completion using
    /// `source <(kubie generate-completion)`. This can be added to your shell's
    /// configuration file to enable completion automatically.
    #[clap(name = "generate-completion")]
    GenerateCompletion(GenerateCompletionCommand),
}

#[derive(Debug, Parser)]
pub struct KubieInfo {
    #[clap(subcommand)]
    pub kind: KubieInfoKind,
}

/// Type of info the user is requesting.
#[derive(Debug, Parser)]
pub enum KubieInfoKind {
    /// Get the current shell's context name.
    #[clap(name = "ctx")]
    Context,
    /// Get the current shell's namespace name.
    #[clap(name = "ns")]
    Namespace,
    /// Get the current depth of contexts.
    #[clap(name = "depth")]
    Depth,
}

#[derive(Debug, Parser)]
pub struct GenerateCompletionCommand {
    /// The shell to generate the completion script for. Determined automatically if omitted.
    #[clap(value_enum)]
    pub shell: Option<Shell>,
}

/// Generate a completion script.
pub fn generate_completion(command: GenerateCompletionCommand) {
    let mut app = Kubie::command();
    let bin_name = env!("CARGO_BIN_NAME");
    let shell = determine_shell(command);
    generate(shell, &mut app, bin_name, &mut std::io::stdout());
}

fn determine_shell(command: GenerateCompletionCommand) -> Shell {
    if let Some(shell) = command.shell {
        shell
    } else if let Some(shell) = Shell::from_env() {
        shell
    } else {
        eprintln!("Could not determine shell from environment. Please specify the shell.");
        std::process::exit(1);
    }
}
