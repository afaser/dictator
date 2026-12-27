use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub struct Key {
    value: String,
}

impl Key {
    #[cfg(test)]
    pub fn for_test(value: &str) -> Self {
        Self {
            value: value.to_string(),
        }
    }

    pub fn load(path: &Path) -> Result<Self, KeyError> {
        let metadata = match std::fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(KeyError {
                    path: path.to_path_buf(),
                    problem: KeyProblem::Missing,
                });
            }
            Err(_) => {
                return Err(KeyError {
                    path: path.to_path_buf(),
                    problem: KeyProblem::ReadFailed,
                });
            }
        };
        if !metadata.is_file() {
            return Err(KeyError {
                path: path.to_path_buf(),
                problem: KeyProblem::ReadFailed,
            });
        }
        let current_uid = unsafe { libc::geteuid() };
        if metadata.uid() != current_uid {
            return Err(KeyError {
                path: path.to_path_buf(),
                problem: KeyProblem::NotOwned,
            });
        }
        let mode = metadata.mode() & 0o777;
        if mode != 0o600 {
            return Err(KeyError {
                path: path.to_path_buf(),
                problem: KeyProblem::InsecureMode(mode),
            });
        }
        let content = std::fs::read_to_string(path).map_err(|_| KeyError {
            path: path.to_path_buf(),
            problem: KeyProblem::ReadFailed,
        })?;
        let value = content.trim();
        if value.is_empty() {
            return Err(KeyError {
                path: path.to_path_buf(),
                problem: KeyProblem::Empty,
            });
        }
        Ok(Self {
            value: value.to_string(),
        })
    }

    pub fn value(&self) -> &str {
        &self.value
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyProblem {
    Missing,
    Empty,
    NotOwned,
    InsecureMode(u32),
    ReadFailed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyError {
    path: PathBuf,
    problem: KeyProblem,
}

impl KeyError {
    #[cfg(test)]
    pub fn missing_for_test(path: PathBuf) -> Self {
        Self {
            path,
            problem: KeyProblem::Missing,
        }
    }

    pub fn message(&self) -> String {
        let path = self.path.display();
        match self.problem {
            KeyProblem::Missing => format!(
                "OpenCode Zen key not found at {path}. Save your key there and run: chmod 600 {path}"
            ),
            KeyProblem::Empty => format!(
                "OpenCode Zen key file {path} is empty. Save your key there and run: chmod 600 {path}"
            ),
            KeyProblem::NotOwned => format!(
                "OpenCode Zen key file {path} must be owned by you. Run: chown $USER {path}"
            ),
            KeyProblem::InsecureMode(mode) => format!(
                "OpenCode Zen key file {path} must have mode 0600 (found {mode:04o}). Run: chmod 600 {path}"
            ),
            KeyProblem::ReadFailed => format!(
                "Couldn't read OpenCode Zen key file {path}. Check that it is a regular file owned by you with mode 0600."
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dictator-key-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn write_key(path: &Path, content: &str, mode: u32) {
        std::fs::write(path, content).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn missing_key_reports_missing() {
        let path = temp_path("zen.key");

        let error = Key::load(&path).err().unwrap();

        assert_eq!(error.problem, KeyProblem::Missing);
    }

    #[test]
    fn empty_key_reports_empty() {
        let path = temp_path("zen.key");
        write_key(&path, "  \n", 0o600);

        let error = Key::load(&path).err().unwrap();

        assert_eq!(error.problem, KeyProblem::Empty);
    }

    #[test]
    fn insecure_mode_reports_mode() {
        let path = temp_path("zen.key");
        write_key(&path, "secret", 0o644);

        let error = Key::load(&path).err().unwrap();

        assert_eq!(error.problem, KeyProblem::InsecureMode(0o644));
    }

    #[test]
    fn valid_key_loads_trimmed_value() {
        let path = temp_path("zen.key");
        write_key(&path, " secret \n", 0o600);

        let key = Key::load(&path).unwrap();

        assert_eq!(key.value(), "secret");
    }
}
