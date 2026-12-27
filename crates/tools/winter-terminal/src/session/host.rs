//! Where a terminal's commands run: this machine, a host reached over ssh, or
//! a container, read from the command line of the program in the foreground.

use winter_base::remote::{SSH_LOGIN_OPTIONS, SshLogin};

use super::program::unwrapped;

// ========================================================================
// Constants
// ========================================================================

/// The ssh program.
const SSH: &str = "ssh";

/// The ssh options that take a value as the next argument, so the value is
/// never read as the destination.
const SSH_VALUE_FLAGS: &str = "BbcDEeFIiJLlmOoPpQRSWw";

/// Those of them that say how to reach the host and log in to it, which a
/// second login there needs too. The rest are the first one's own business:
/// its forwardings, its log, its escape key.
const SSH_LOGIN_FLAGS: &str = "BbcFIiJlmoPpS";

/// The ssh options without a value that a second login needs too: which
/// Internet protocol to use.
const SSH_LOGIN_SWITCHES: &str = "46";

/// The scheme of ssh's URI form of a destination, `ssh://user@host:port`.
const SSH_SCHEME: &str = "ssh://";

/// The programs that run containers, whose command lines read alike.
const CONTAINER_PROGRAMS: [&str; 2] = ["docker", "podman"];

/// The container subcommands that put a shell inside a running container,
/// naming it as their first argument.
const CONTAINER_ENTRY_COMMANDS: [&str; 2] = ["attach", "exec"];

/// The subcommand grouping the container commands (`docker container exec`).
const CONTAINER_GROUP: &str = "container";

/// The subcommand grouping the compose commands, whose `exec` and `run` name
/// a service rather than a container.
const COMPOSE_GROUP: &str = "compose";

/// The compose subcommands that put a shell inside a service.
const COMPOSE_ENTRY_COMMANDS: [&str; 2] = ["exec", "run"];

/// The container options, at any level, that take a value as the next
/// argument, so the value is never read as a subcommand or a name.
const CONTAINER_VALUE_FLAGS: [&str; 18] = [
    "--config",
    "--context",
    "--detach-keys",
    "--env",
    "--env-file",
    "--file",
    "--host",
    "--log-level",
    "--project-name",
    "--user",
    "--workdir",
    "-H",
    "-c",
    "-e",
    "-f",
    "-p",
    "-u",
    "-w",
];

// ========================================================================
// Data Structures
// ========================================================================

/// Where a terminal's commands run, by the name the status bar shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Host {
    /// Inside a container: the container's or the service's name, or the
    /// program's own when the command line names neither.
    Container(String),
    /// This machine.
    Local,
    /// A host reached over ssh, by the name it was given.
    Ssh(String),
}

// ========================================================================
// Host
// ========================================================================

impl Host {
    /// The name of the host or container, for one that is not this machine.
    pub fn remote_name(&self) -> Option<&str> {
        match self {
            Host::Container(name) | Host::Ssh(name) => Some(name),
            Host::Local => None,
        }
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// Where the program run by `argv` puts its terminal: a remote host for
/// `ssh`, a container for `docker exec` and its kin, and this machine for
/// anything else.
pub fn host_of_command(argv: &[String]) -> Host {
    // `sudo ssh box` reaches `box` as surely as `ssh box` does.
    let Some((program, args)) = unwrapped(argv).split_first() else {
        return Host::Local;
    };
    let name = program.rsplit('/').next().unwrap_or(program);
    if name == SSH {
        return login_of_command(argv).map_or(Host::Local, |login| Host::Ssh(login.host));
    }
    if CONTAINER_PROGRAMS.contains(&name) {
        return container_of(args).map_or(Host::Local, |container| {
            Host::Container(container.unwrap_or_else(|| name.to_string()))
        });
    }
    Host::Local
}

/// How the ssh command line `argv` logs in to its host, to log in there
/// again; `None` for any other program, or an ssh that connects nowhere.
pub(super) fn login_of_command(argv: &[String]) -> Option<SshLogin> {
    let (program, args) = unwrapped(argv).split_first()?;
    let name = program.rsplit('/').next().unwrap_or(program);
    if name != SSH {
        return None;
    }
    let mut options = Vec::new();
    let mut destination = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            destination = destination.or_else(|| args.next());
            break;
        }
        let Some(flags) = arg.strip_prefix('-') else {
            // Options may follow the destination too; the next word after
            // it starts the command the host runs.
            if destination.is_some() {
                break;
            }
            destination = Some(arg);
            continue;
        };
        // Flags bundle (`-tt`, `-p22`): the first one taking a value takes
        // the rest of the argument, or the next one when nothing is left.
        for (at, flag) in flags.char_indices() {
            if SSH_LOGIN_SWITCHES.contains(flag) {
                options.push(format!("-{flag}"));
            }
            if !SSH_VALUE_FLAGS.contains(flag) {
                continue;
            }
            let rest = &flags[at + flag.len_utf8()..];
            let value = match rest.is_empty() {
                true => args.next().map(String::as_str),
                false => Some(rest),
            };
            // Winter's own options, in a login it made again, are not part
            // of how the first one was made.
            if let Some(value) = value
                && SSH_LOGIN_FLAGS.contains(flag)
                && !SSH_LOGIN_OPTIONS.contains(&value)
            {
                options.extend([format!("-{flag}"), value.to_string()]);
            }
            break;
        }
    }
    let destination = destination?.clone();
    Some(SshLogin {
        dir: None,
        host: bare_host(&destination),
        destination,
        options,
    })
}

/// `destination` without its scheme, user, and port: `ssh://me@box:22` is
/// `box`.
fn bare_host(destination: &str) -> String {
    let uri = destination.strip_prefix(SSH_SCHEME);
    let destination = uri.unwrap_or(destination);
    let host = destination.rsplit('@').next().unwrap_or(destination);
    // Only the URI form carries a port; a bare destination's colon is part
    // of the name ssh is given.
    match uri {
        Some(_) => host.split(':').next().unwrap_or(host).to_string(),
        None => host.to_string(),
    }
}

/// What a container command line enters: `Some` with the container's or
/// service's name when it names one, `Some(None)` for a container it does
/// not name (`docker run`), and `None` when it enters none at all.
fn container_of(args: &[String]) -> Option<Option<String>> {
    let mut words = positionals(args);
    let mut command = words.next()?;
    if command == CONTAINER_GROUP {
        command = words.next()?;
    }
    if command == COMPOSE_GROUP {
        let command = words.next()?;
        return COMPOSE_ENTRY_COMMANDS
            .contains(&command)
            .then(|| words.next().map(str::to_string));
    }
    if command == "run" {
        return Some(named(args));
    }
    CONTAINER_ENTRY_COMMANDS
        .contains(&command)
        .then(|| words.next().map(str::to_string))
}

/// The arguments that are neither options nor options' values, in order.
fn positionals(args: &[String]) -> impl Iterator<Item = &str> {
    let mut args = args.iter().map(String::as_str);
    std::iter::from_fn(move || {
        loop {
            let arg = args.next()?;
            if !arg.starts_with('-') {
                return Some(arg);
            }
            if CONTAINER_VALUE_FLAGS.contains(&arg) {
                args.next();
            }
        }
    })
}

/// The name a `docker run` gives its container with `--name`, if any.
fn named(args: &[String]) -> Option<String> {
    args.iter()
        .enumerate()
        .find_map(|(at, arg)| match arg.strip_prefix("--name=") {
            Some(name) => Some(name.to_string()),
            None => (arg == "--name")
                .then(|| args.get(at + 1).cloned())
                .flatten(),
        })
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn host(line: &str) -> Host {
        let argv: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        host_of_command(&argv)
    }

    #[test]
    fn test_ssh_names_the_host_past_its_options_and_user() {
        assert_eq!(host("ssh box"), Host::Ssh("box".into()));
        assert_eq!(host("/usr/bin/ssh me@box"), Host::Ssh("box".into()));
        assert_eq!(
            host("ssh -p 2222 -i key -t box ls"),
            Host::Ssh("box".into())
        );
        assert_eq!(host("ssh -tt -p2222 box"), Host::Ssh("box".into()));
        assert_eq!(host("ssh -o Port=22 -- me@box"), Host::Ssh("box".into()));
        assert_eq!(host("ssh ssh://me@box:2222"), Host::Ssh("box".into()));
        assert_eq!(host("ssh -V"), Host::Local, "connects nowhere");
    }

    #[test]
    fn test_a_wrapper_in_front_of_ssh_or_docker_still_reaches_its_host() {
        // Regression: only the first argument was read, so `sudo ssh box`
        // counted as this machine.
        assert_eq!(host("sudo ssh box"), Host::Ssh("box".into()));
        assert_eq!(
            host("env TERM=xterm ssh -p 22 me@box"),
            Host::Ssh("box".into())
        );
        assert_eq!(
            host("sudo -u ann docker exec -it web bash"),
            Host::Container("web".into())
        );
        assert_eq!(host("sudo -i"), Host::Local);
    }

    #[test]
    fn test_a_container_shell_names_the_container_past_its_options() {
        assert_eq!(
            host("docker exec -it -u root -w /app web bash"),
            Host::Container("web".into())
        );
        assert_eq!(
            host("docker --context prod container exec -e A=1 web sh"),
            Host::Container("web".into())
        );
        assert_eq!(host("podman attach db"), Host::Container("db".into()));
        assert_eq!(
            host("docker compose -f dev.yml exec api sh"),
            Host::Container("api".into())
        );
    }

    #[test]
    fn test_docker_run_is_named_by_name_or_else_by_the_program() {
        assert_eq!(
            host("docker run --rm -it --name scratch ubuntu"),
            Host::Container("scratch".into())
        );
        assert_eq!(
            host("docker run --name=scratch ubuntu"),
            Host::Container("scratch".into())
        );
        assert_eq!(
            host("docker run -it ubuntu"),
            Host::Container("docker".into())
        );
    }

    #[test]
    fn test_a_login_keeps_how_it_connects_and_leaves_the_rest() {
        let login = |line: &str| {
            let argv: Vec<String> = line.split_whitespace().map(str::to_string).collect();
            login_of_command(&argv).map(|login| (login.destination, login.options.join(" ")))
        };
        let some = |to: &str, options: &str| Some((to.to_string(), options.to_string()));
        assert_eq!(
            login("ssh -vA4p2222 -L 80:x:80 -i key -J hop me@box -l ann top -p 1"),
            some("me@box", "-4 -p 2222 -i key -J hop -l ann"),
            "options after the host count, the command's own do not"
        );
        assert_eq!(
            login("ssh -o ClearAllForwardings=yes -o RemoteCommand=none -p 22 -t -- box tmux"),
            some("box", "-p 22"),
            "a login made again reads as the first"
        );
        assert_eq!(
            login("ssh -o ControlMaster=auto -o ControlPath=/run/ssh/%C me@box"),
            some("me@box", "-o ControlMaster=auto -o ControlPath=/run/ssh/%C"),
            "a shared connection is found again"
        );
        assert_eq!(login("vim ssh"), None);
        assert_eq!(login("ssh -V"), None, "connects nowhere");
    }

    #[test]
    fn test_commands_that_enter_nothing_stay_local() {
        assert_eq!(host("docker ps"), Host::Local);
        assert_eq!(host("docker build -t x ."), Host::Local);
        assert_eq!(host("vim notes.md"), Host::Local);
        assert_eq!(host_of_command(&[]), Host::Local);
    }
}
