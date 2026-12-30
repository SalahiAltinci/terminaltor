//! The open tabs, kept in a file for the next start: their names, splits, folders and
//! conversations with AI agents. Other programs in them end with the app.

use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{agents::Conversation, config, panes::Axis};

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Session {
    pub active: usize,
    #[serde(default)]
    pub tabs: Vec<SavedTab>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct SavedTab {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Position of the active pane in the order of the layout.
    pub active: usize,
    pub zoomed: bool,
    pub layout: Layout,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    Pane {
        #[serde(skip_serializing_if = "Option::is_none")]
        directory: Option<PathBuf>,
        #[serde(skip_serializing_if = "Option::is_none")]
        conversation: Option<Conversation>,
    },
    Split {
        axis: Axis,
        ratio: f32,
        first: Box<Layout>,
        second: Box<Layout>,
    },
}

pub fn path() -> PathBuf {
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| config::home().join(".local/state"));
    base.join("terminaltor").join("session.toml")
}

/// Without a file, or with a broken one, the terminal starts with a new tab.
pub fn load(path: &Path) -> Session {
    fs::read_to_string(path)
        .ok()
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save(path: &Path, session: &Session) -> io::Result<()> {
    let text = toml::to_string(session).map_err(io::Error::other)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // In two steps, so the old tabs survive if the Mac turns off in between. Names of
    // folders are nobody else's business.
    let new = path.with_extension("new");
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(text.as_bytes())?;
    fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(directory: Option<&str>) -> Layout {
        Layout::Pane {
            directory: directory.map(PathBuf::from),
            conversation: None,
        }
    }

    fn agent(agent: &str, id: Option<&str>) -> Layout {
        Layout::Pane {
            directory: Some("/tmp/ğ".into()),
            conversation: Some(Conversation {
                agent: agent.into(),
                id: id.map(String::from),
            }),
        }
    }

    #[test]
    fn comes_back_as_it_was_saved() {
        let folder = env::temp_dir().join(format!("terminaltor-session-{}", std::process::id()));
        let path = folder.join("state").join("session.toml");
        assert_eq!(load(&path), Session::default());

        let session = Session {
            active: 1,
            tabs: vec![
                SavedTab {
                    name: None,
                    active: 0,
                    zoomed: false,
                    layout: pane(None),
                },
                SavedTab {
                    name: Some("sunucu \"ğ\"\n= [1]".into()),
                    active: 2,
                    zoomed: true,
                    layout: Layout::Split {
                        axis: Axis::Horizontal,
                        ratio: 0.3,
                        first: Box::new(pane(Some("/usr/a folder"))),
                        second: Box::new(Layout::Split {
                            axis: Axis::Vertical,
                            ratio: 0.5,
                            first: Box::new(agent("claude", Some("3a32a027"))),
                            second: Box::new(agent("codex", None)),
                        }),
                    },
                },
            ],
        };
        for session in [session, Session::default()] {
            save(&path, &session).unwrap();
            assert_eq!(load(&path), session);
        }

        fs::write(&path, "active = 1\ntabs = 3").unwrap();
        assert_eq!(load(&path), Session::default());
        fs::remove_dir_all(folder).unwrap();
    }
}
