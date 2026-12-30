//! AI agents keep their conversations on the disk. When one is open as the app ends, the
//! next start opens the same conversation again, or tells how to.

use std::{
    env,
    ffi::c_int,
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{config, process};

/// Agents that do not tell which conversation is open: the program, its name, and the
/// command that continues the last one of the current folder. Agents that would open the
/// last one of any folder do not belong here.
const BY_FOLDER: [(&str, &str, &str); 3] = [
    ("codex", "Codex", "codex resume --last"),
    ("gemini", "Gemini CLI", "gemini --resume"),
    ("opencode", "OpenCode", "opencode --continue"),
];

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Conversation {
    pub agent: String,
    /// Only Claude Code tells it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

impl Conversation {
    /// The conversation that is open in this process.
    pub fn of(process: c_int) -> Option<Self> {
        claude_session(&claude_folder(), process, process::info(process)?.started)
            .or_else(|| by_folder(&process::arguments(process)?))
    }

    /// What to type into the shell to open it again.
    pub fn command(&self) -> Option<String> {
        self.command_with(&claude_folder())
    }

    fn command_with(&self, claude_folder: &Path) -> Option<String> {
        if self.agent == "claude" {
            // The ID becomes part of a command.
            let id = self.id.as_deref().filter(|id| is_id(id))?;
            // Claude Code saves a conversation with its first message.
            return Some(if has_messages(claude_folder, id) {
                format!("claude --resume {id}")
            } else {
                "claude".into()
            });
        }
        let (_, _, command) = self.by_folder()?;
        Some((*command).into())
    }

    fn by_folder(&self) -> Option<&'static (&'static str, &'static str, &'static str)> {
        BY_FOLDER.iter().find(|(agent, ..)| *agent == self.agent)
    }

    pub fn name(&self) -> Option<&'static str> {
        if self.agent == "claude" {
            return Some("Claude Code");
        }
        self.by_folder().map(|(_, name, _)| *name)
    }

    /// What the terminal shows above the prompt when it does not open the conversation.
    pub fn hint(&self) -> Option<String> {
        let (name, command) = (self.name()?, self.command()?);
        Some(format!(
            "{name} was open here. To continue: \x1b[1m{command}\x1b[0m\r\n\
             \x1b[2mTerminaltor can do this for you. Turn it on in the settings, on the \
             Window page.\x1b[0m\r\n\r\n"
        ))
    }
}

fn claude_folder() -> PathBuf {
    env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| config::home().join(".claude"))
}

fn is_id(id: &str) -> bool {
    id.len() == 36
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
        && !id.starts_with('-')
}

/// Claude Code keeps a file for each of its processes, with the open conversation.
fn claude_session(folder: &Path, process: c_int, started: u64) -> Option<Conversation> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Open {
        session_id: String,
        kind: String,
        /// In milliseconds since 1970.
        started_at: u64,
    }

    let file = folder.join("sessions").join(format!("{process}.json"));
    let open: Open = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;
    // After a crash the file stays, and later another program can get the same number.
    let is_current = open.started_at / 1000 >= started;
    (is_current && open.kind == "interactive" && is_id(&open.session_id)).then(|| Conversation {
        agent: "claude".into(),
        id: Some(open.session_id),
    })
}

fn has_messages(claude_folder: &Path, id: &str) -> bool {
    let Ok(projects) = fs::read_dir(claude_folder.join("projects")) else {
        return false;
    };
    let file = format!("{id}.jsonl");
    projects
        .flatten()
        .any(|project| project.path().join(&file).is_file())
}

fn by_folder(arguments: &[String]) -> Option<Conversation> {
    let name = |argument: &str| Some(Path::new(argument).file_stem()?.to_str()?.to_string());
    let mut arguments = arguments.iter().map(String::as_str);
    let mut program = name(arguments.next()?)?;
    if program == "node" {
        program = name(arguments.find(|argument| !argument.starts_with('-'))?)?;
    }
    BY_FOLDER.iter().find(|(agent, ..)| *agent == program)?;
    // `opencode serve` or `codex exec` is no conversation.
    let is_subcommand = |word: &str| {
        word != "resume"
            && !word.starts_with('-')
            && word
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
    };
    (!arguments.next().is_some_and(is_subcommand)).then_some(Conversation {
        agent: program,
        id: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "3a32a027-bf35-4f7d-b4be-66004a7a3ce2";

    fn claude(id: &str) -> Conversation {
        Conversation {
            agent: "claude".into(),
            id: Some(id.into()),
        }
    }

    #[test]
    fn finds_the_open_conversation_of_claude() {
        let folder = env::temp_dir().join(format!("terminaltor-claude-{}", std::process::id()));
        let project = folder.join("projects").join("-usr-share");
        fs::create_dir_all(folder.join("sessions")).unwrap();
        fs::create_dir_all(&project).unwrap();
        let open = |id: &str, kind: &str| {
            let text = format!(
                r#"{{"pid":7,"sessionId":"{id}","kind":"{kind}","startedAt":1798629584712,"new":[]}}"#
            );
            fs::write(folder.join("sessions/7.json"), text).unwrap();
            claude_session(&folder, 7, 1_798_629_584)
        };

        assert_eq!(open(ID, "interactive"), Some(claude(ID)));
        assert_eq!(open(ID, "background"), None);
        assert_eq!(open("$(date)", "interactive"), None);
        open(ID, "interactive");
        assert_eq!(claude_session(&folder, 7, 1_798_629_585), None);
        assert_eq!(claude_session(&folder, 8, 0), None);

        let command = |id: &str| claude(id).command_with(&folder);
        assert_eq!(command(ID).unwrap(), "claude");
        fs::write(project.join(format!("{ID}.jsonl")), "").unwrap();
        assert_eq!(command(ID).unwrap(), format!("claude --resume {ID}"));
        assert_eq!(command("$(date)"), None);
        assert_eq!(command(&format!("--{}", &ID[2..])), None);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn knows_other_agents_by_their_command_line() {
        let agent = |line: &str| {
            let arguments: Vec<String> = line.split(' ').map(String::from).collect();
            by_folder(&arguments).map(|conversation| conversation.agent)
        };
        for (line, name) in [
            ("opencode", "opencode"),
            ("/opt/homebrew/bin/opencode --continue", "opencode"),
            ("codex resume --last", "codex"),
            ("node /opt/homebrew/bin/codex -m x", "codex"),
            ("node --no-warnings /usr/local/bin/gemini", "gemini"),
            ("node /x/gemini.js --resume", "gemini"),
        ] {
            assert_eq!(agent(line).as_deref(), Some(name), "{line}");
        }
        for line in [
            "opencode serve",
            "codex exec x",
            "node",
            "vim codex",
            "-zsh",
        ] {
            assert_eq!(agent(line), None, "{line}");
        }
    }

    #[test]
    fn ignores_agents_it_does_not_know() {
        let conversation = Conversation {
            agent: "rm -rf".into(),
            id: None,
        };
        assert_eq!(conversation.command(), None);
        assert_eq!(conversation.hint(), None);
    }
}
