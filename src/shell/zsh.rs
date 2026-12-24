use std::env;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result};
use tempfile::tempdir;

use super::ShellSpawnInfo;

fn write_startup_files(dir: &Path, info: &ShellSpawnInfo) -> Result<()> {
    let zshenv_path = dir.join(".zshenv");
    let zshenv = File::create(zshenv_path).context("Could not open zshenv file")?;
    let mut zshenv_buf = BufWriter::new(zshenv);
    write!(
        zshenv_buf,
        r#"
# Prevent zsh from sourcing /etc/zshrc while ZDOTDIR still points to kubie's temp dir,
# which on macOS would set HISTFILE and session dirs inside the ephemeral temp dir.
if [[ ! -o globalrcs ]] ; then
    _KUBIE_HAD_NO_GLOBAL_RCS=1
fi
setopt NO_GLOBAL_RCS
"#
    )?;
    zshenv_buf.flush()?;

    let zshrc_path = dir.join(".zshrc");
    let zshrc = File::create(zshrc_path).context("Could not open zshrc file")?;
    let mut zshrc_buf = BufWriter::new(zshrc);
    write!(
        zshrc_buf,
        r#"
# Reference for loading behavior
# https://shreevatsa.wordpress.com/2008/03/30/zshbash-startup-files-loading-order-bashrc-zshrc-etc/

# Restore GLOBAL_RCS and the user's original ZDOTDIR before loading any rc files
# so that HISTFILE, session state, and plugins resolve against the real user directory.
if [[ -z "$_KUBIE_HAD_NO_GLOBAL_RCS" ]] ; then
    setopt GLOBAL_RCS
fi
unset _KUBIE_HAD_NO_GLOBAL_RCS

if [[ -n "$_KUBIE_ORIG_ZDOTDIR" ]] ; then
    export ZDOTDIR="$_KUBIE_ORIG_ZDOTDIR"
else
    unset ZDOTDIR
fi
unset _KUBIE_ORIG_ZDOTDIR

if [[ -f "${{ZDOTDIR:-$HOME}}/.zshenv" ]] ; then
    source "${{ZDOTDIR:-$HOME}}/.zshenv"
fi

_KUBIE_LOGIN_SHELL=0
if [[ "$OSTYPE" == "darwin"* ]] ; then
    _KUBIE_LOGIN_SHELL=1
fi

if [[ "$_KUBIE_LOGIN_SHELL" == "1" ]] ; then
    if [[ -o globalrcs ]] ; then
        if [[ -f "/etc/zprofile" ]] ; then
            source "/etc/zprofile"
        elif [[ -f "/etc/zsh/zprofile" ]] ; then
            source "/etc/zsh/zprofile"
        fi
    fi

    if [[ -f "${{ZDOTDIR:-$HOME}}/.zprofile" ]] ; then
        source "${{ZDOTDIR:-$HOME}}/.zprofile"
    fi
fi

if [[ -o globalrcs ]] ; then
    if [[ -f "/etc/zshrc" ]] ; then
        source "/etc/zshrc"
    elif [[ -f "/etc/zsh/zshrc" ]] ; then
        source "/etc/zsh/zshrc"
    fi
fi

if [[ -f "${{ZDOTDIR:-$HOME}}/.zshrc" ]] ; then
    source "${{ZDOTDIR:-$HOME}}/.zshrc"
fi

if [[ "$_KUBIE_LOGIN_SHELL" == "1" ]] ; then
    if [[ -o globalrcs ]] ; then
        if [[ -f "/etc/zlogin" ]] ; then
            source "/etc/zlogin"
        elif [[ -f "/etc/zsh/zlogin" ]] ; then
            source "/etc/zsh/zlogin"
        fi
    fi

    if [[ -f "${{ZDOTDIR:-$HOME}}/.zlogin" ]] ; then
        source "${{ZDOTDIR:-$HOME}}/.zlogin"
    fi
fi

unset _KUBIE_LOGIN_SHELL

autoload -Uz add-zsh-hook

# This function sets the proper KUBECONFIG variable before a command runs,
# in case something overwrote it.
function __kubie_cmd_pre_exec__() {{
    export KUBECONFIG="$KUBIE_KUBECONFIG"
}}

add-zsh-hook preexec __kubie_cmd_pre_exec__
"#,
    )?;

    if !info.settings.prompt.disable {
        write!(
            zshrc_buf,
            r#"
# Activate prompt substitution.
setopt PROMPT_SUBST

# This function fixes the prompt via a precmd hook.
function __kubie_cmd_pre_cmd__() {{
    local KUBIE_PROMPT=$'{}'

    # If KUBIE_ZSH_USE_RPS1 is set, we use RPS1 instead of PS1.
    if [[ "$KUBIE_ZSH_USE_RPS1" == "1" ]] ; then

        # Avoid modifying RPS1 again if the RPS1 has not been reset.
        if [[ "$RPS1" != *"$KUBIE_PROMPT"* ]] ; then

            # If RPS1 is empty, we do not seperate with a space.
            if [[ -z "$RPS1" ]] ; then
                RPS1="$KUBIE_PROMPT"
            else
                RPS1="$KUBIE_PROMPT $RPS1"
            fi
        fi
    else
        # Avoid modifying PS1 again if the PS1 has not been reset.
        if [[ "$PS1" != *"$KUBIE_PROMPT"* ]] ; then
            PS1="$KUBIE_PROMPT $PS1"
        fi
    fi
}}

# When promptinit is activated, a precmd hook which updates PS1 is installed.
# In order to inject the kubie PS1 when promptinit is activated, we must
# also add our own precmd hook which modifies PS1 after promptinit themes.
add-zsh-hook precmd __kubie_cmd_pre_cmd__
"#,
            info.prompt
        )?;
    }

    if !info.settings.hooks.start_ctx.is_empty() {
        write!(zshrc_buf, "{}", info.settings.hooks.start_ctx)?;
    }

    zshrc_buf.flush()?;
    Ok(())
}

pub fn spawn_shell(info: &ShellSpawnInfo) -> Result<()> {
    let dir = tempdir()?;
    write_startup_files(dir.path(), info)?;

    let mut cmd = Command::new("zsh");
    if let Ok(orig_zdotdir) = env::var("ZDOTDIR") {
        if !orig_zdotdir.is_empty() {
            cmd.env("_KUBIE_ORIG_ZDOTDIR", orig_zdotdir);
        }
    }
    cmd.env("ZDOTDIR", dir.path());
    info.env_vars.apply(&mut cmd);

    let mut child = cmd.spawn()?;
    child.wait()?;

    if !info.settings.hooks.stop_ctx.is_empty() {
        let temp_exit_hook_file = tempfile::Builder::new()
            .prefix("kubie-zsh-exit-hook")
            .suffix(".zsh")
            .tempfile()?;
        let mut temp_exit_hook_file_buf = BufWriter::new(temp_exit_hook_file.as_file());

        write!(temp_exit_hook_file_buf, "{}", info.settings.hooks.stop_ctx)?;

        temp_exit_hook_file_buf.flush()?;
        let mut exit_cmd = Command::new("zsh");
        exit_cmd.arg(temp_exit_hook_file.path());
        info.env_vars.apply(&mut exit_cmd);

        let mut child = exit_cmd.spawn()?;
        child.wait()?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::Stdio;

    use super::*;
    use crate::settings::Settings;
    use crate::shell::EnvVars;

    fn run_kubie_zsh(home: &Path, orig_zdotdir: Option<&Path>, command: &str) -> String {
        let mut settings = Settings::default();
        settings.prompt.disable = true;
        let info = ShellSpawnInfo {
            settings: &settings,
            env_vars: EnvVars::new(),
            prompt: String::new(),
        };

        let kubie_dir = tempdir().unwrap();
        write_startup_files(kubie_dir.path(), &info).unwrap();

        let mut cmd = Command::new("zsh");
        cmd.args(["-i", "-c", command])
            .env("HOME", home)
            .env("ZDOTDIR", kubie_dir.path())
            .env_remove("HISTFILE")
            .env_remove("_KUBIE_ORIG_ZDOTDIR")
            .env_remove("TERM_SESSION_ID")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        if let Some(zdotdir) = orig_zdotdir {
            cmd.env("_KUBIE_ORIG_ZDOTDIR", zdotdir);
        }

        let output = cmd.output().unwrap();
        assert!(output.status.success(), "zsh exited with {}", output.status);
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    #[test]
    fn test_zsh_shares_real_histfile_and_restores_zdotdir() {
        if which::which("zsh").is_err() {
            return;
        }

        let home = tempdir().unwrap();
        fs::write(home.path().join(".zsh_history"), "echo existing-cmd\n").unwrap();
        fs::write(
            home.path().join(".zshrc"),
            r#"
[ -z "$HISTFILE" ] && HISTFILE="$HOME/.zsh_history"
HISTSIZE=1000
SAVEHIST=1000
setopt SHARE_HISTORY
"#,
        )
        .unwrap();

        let out = run_kubie_zsh(
            home.path(),
            None,
            r#"print -r -- "ZDOTDIR=${ZDOTDIR:-UNSET}"; print -r -- "HISTFILE=$HISTFILE"; fc -R; fc -l 1; print -s "echo from-kubie-shell"; fc -A"#,
        );

        let expected_hist = home.path().join(".zsh_history");
        assert!(out.contains("ZDOTDIR=UNSET\n"), "unexpected stdout: {out}");
        assert!(
            out.contains(&format!("HISTFILE={}\n", expected_hist.display())),
            "unexpected stdout: {out}"
        );
        assert!(out.contains("echo existing-cmd"), "existing history not read: {out}");

        let saved_hist = fs::read_to_string(&expected_hist).unwrap();
        assert!(saved_hist.contains("echo existing-cmd"), "history lost: {saved_hist}");
        assert!(
            saved_hist.contains("echo from-kubie-shell"),
            "new command not persisted to real HISTFILE: {saved_hist}"
        );
    }

    #[test]
    fn test_zsh_preserves_custom_zdotdir_from_env() {
        if which::which("zsh").is_err() {
            return;
        }

        let home = tempdir().unwrap();
        let custom_zdotdir = home.path().join("custom-zsh");
        fs::create_dir_all(&custom_zdotdir).unwrap();
        fs::write(
            custom_zdotdir.join(".zshrc"),
            r#"
[ -z "$HISTFILE" ] && HISTFILE="${ZDOTDIR:-$HOME}/.zsh_history"
CUSTOM_RC_LOADED=1
"#,
        )
        .unwrap();

        let out = run_kubie_zsh(
            home.path(),
            Some(&custom_zdotdir),
            r#"print -r -- "ZDOTDIR=$ZDOTDIR"; print -r -- "HISTFILE=$HISTFILE"; print -r -- "LOADED=$CUSTOM_RC_LOADED""#,
        );

        assert!(
            out.contains(&format!("ZDOTDIR={}\n", custom_zdotdir.display())),
            "unexpected stdout: {out}"
        );
        assert!(
            out.contains(&format!("HISTFILE={}\n", custom_zdotdir.join(".zsh_history").display())),
            "unexpected stdout: {out}"
        );
        assert!(out.contains("LOADED=1\n"), "unexpected stdout: {out}");
    }

    #[test]
    fn test_zsh_respects_zdotdir_set_in_zshenv() {
        if which::which("zsh").is_err() {
            return;
        }

        let home = tempdir().unwrap();
        let custom_zdotdir = home.path().join("env-zsh");
        fs::create_dir_all(&custom_zdotdir).unwrap();
        fs::write(
            home.path().join(".zshenv"),
            format!("export ZDOTDIR=\"{}\"\n", custom_zdotdir.display()),
        )
        .unwrap();
        fs::write(
            custom_zdotdir.join(".zshrc"),
            r#"
[ -z "$HISTFILE" ] && HISTFILE="${ZDOTDIR:-$HOME}/.zsh_history"
ENV_ZDOT_LOADED=1
"#,
        )
        .unwrap();

        let out = run_kubie_zsh(
            home.path(),
            None,
            r#"print -r -- "ZDOTDIR=$ZDOTDIR"; print -r -- "HISTFILE=$HISTFILE"; print -r -- "LOADED=$ENV_ZDOT_LOADED""#,
        );

        assert!(
            out.contains(&format!("ZDOTDIR={}\n", custom_zdotdir.display())),
            "unexpected stdout: {out}"
        );
        assert!(
            out.contains(&format!("HISTFILE={}\n", custom_zdotdir.join(".zsh_history").display())),
            "unexpected stdout: {out}"
        );
        assert!(out.contains("LOADED=1\n"), "unexpected stdout: {out}");
    }
}
