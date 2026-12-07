//! Where the server may read and write, and how much it may load.
//!
//! Every path a tool receives comes from a language model, and a model can be
//! steered by the documents it reads. The policy confines file access to the
//! configured root directories, bounds what is read into memory, and refuses
//! to overwrite a file the server did not open or save itself unless the call
//! says so.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use zavora_docx::ReadLimits;

/// Environment variable naming the directories the server may use, separated
/// like `PATH` (`:` on Unix, `;` on Windows).
pub const ROOTS_ENV: &str = "DOCX_MCP_ROOTS";
/// Environment variable bounding the size, in bytes, of a file the server reads.
pub const MAX_FILE_BYTES_ENV: &str = "DOCX_MCP_MAX_FILE_BYTES";
/// Environment variable bounding how many documents may be open at once.
pub const MAX_DOCUMENTS_ENV: &str = "DOCX_MCP_MAX_DOCUMENTS";

/// The default bound on a file read from disk: 256 MiB.
pub const DEFAULT_MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
/// The default bound on open documents.
pub const DEFAULT_MAX_DOCUMENTS: usize = 64;

/// What kind of file a write produces; the path must carry one of its extensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    /// A Word document.
    Docx,
    /// A PDF export.
    Pdf,
    /// A PNG page render.
    Png,
}

impl OutputKind {
    fn extensions(self) -> &'static [&'static str] {
        match self {
            OutputKind::Docx => &["docx", "docm", "dotx", "dotm"],
            OutputKind::Pdf => &["pdf"],
            OutputKind::Png => &["png"],
        }
    }
}

/// File-system policy for the server's tools.
///
/// # Example
///
/// ```
/// use docx_mcp_server::policy::FsPolicy;
///
/// let dir = std::env::temp_dir();
/// let policy = FsPolicy::new(vec![dir.clone()]);
/// assert!(policy.resolve_output("report.docx", docx_mcp_server::policy::OutputKind::Docx).is_ok());
/// assert!(policy.resolve_input("/etc/passwd").is_err() || dir.starts_with("/etc"));
/// ```
#[derive(Debug, Clone)]
pub struct FsPolicy {
    roots: Vec<PathBuf>,
    /// Most bytes a file read from disk may hold.
    pub max_file_bytes: u64,
    /// Most documents open at once.
    pub max_documents: usize,
    /// Bounds on what opening a .docx may inflate to.
    pub read_limits: ReadLimits,
}

impl FsPolicy {
    /// A policy confined to `roots`, with default limits. Roots that do not
    /// exist are dropped.
    pub fn new(roots: Vec<PathBuf>) -> Self {
        let roots = roots
            .into_iter()
            .filter_map(|root| match root.canonicalize() {
                Ok(root) if root.is_dir() => Some(root),
                _ => {
                    tracing::warn!(root = %root.display(), "ignoring a root that is not a directory");
                    None
                }
            })
            .collect();
        FsPolicy {
            roots,
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            max_documents: DEFAULT_MAX_DOCUMENTS,
            read_limits: ReadLimits::default(),
        }
    }

    /// The policy configured by the environment: [`ROOTS_ENV`] (default: the
    /// current directory), [`MAX_FILE_BYTES_ENV`] and [`MAX_DOCUMENTS_ENV`].
    ///
    /// A current directory that is the file-system root is not used: a client that launches
    /// the server from `/` would otherwise expose every file. File access then stays disabled
    /// until [`ROOTS_ENV`] names a directory.
    pub fn from_env() -> Self {
        let roots = match std::env::var_os(ROOTS_ENV) {
            Some(value) if !value.is_empty() => std::env::split_paths(&value).collect(),
            _ => match std::env::current_dir() {
                Ok(cwd) if cwd.parent().is_some() => vec![cwd],
                Ok(_) => {
                    tracing::warn!(
                        "the working directory is the file-system root; file access is disabled \
                         until {ROOTS_ENV} names a directory"
                    );
                    Vec::new()
                }
                Err(err) => {
                    tracing::warn!(error = %err, "no working directory; file access is disabled");
                    Vec::new()
                }
            },
        };
        let mut policy = FsPolicy::new(roots);
        if let Some(bytes) = env_number(MAX_FILE_BYTES_ENV) {
            policy.max_file_bytes = bytes;
        }
        if let Some(count) = env_number(MAX_DOCUMENTS_ENV) {
            policy.max_documents = count as usize;
        }
        policy.read_limits.max_total_size =
            policy.read_limits.max_total_size.max(policy.max_file_bytes);
        policy
    }

    /// The directories file access is confined to, canonicalized.
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Resolve a path to read: it must name an existing regular file inside a
    /// root, after symbolic links are followed, no larger than `max_file_bytes`.
    ///
    /// # Errors
    ///
    /// Returns a message suitable for the model when the path is outside the
    /// roots, missing, not a regular file, or too large.
    pub fn resolve_input(&self, path: &str) -> Result<PathBuf, String> {
        let candidate = self.anchor(path)?;
        let resolved = candidate
            .canonicalize()
            .map_err(|e| format!("cannot read '{path}': {e}"))?;
        self.check_inside(&resolved, path)?;
        let meta =
            std::fs::metadata(&resolved).map_err(|e| format!("cannot read '{path}': {e}"))?;
        if !meta.is_file() {
            return Err(format!("'{path}' is not a regular file"));
        }
        if meta.len() > self.max_file_bytes {
            return Err(format!(
                "'{path}' is {} bytes, past the {} byte limit ({MAX_FILE_BYTES_ENV})",
                meta.len(),
                self.max_file_bytes
            ));
        }
        Ok(resolved)
    }

    /// Read a file that [`Self::resolve_input`] accepts, never more than
    /// `max_file_bytes` even if it grows while being read.
    ///
    /// # Errors
    ///
    /// As [`Self::resolve_input`], plus I/O errors.
    pub fn read_input(&self, path: &str) -> Result<(PathBuf, Vec<u8>), String> {
        let resolved = self.resolve_input(path)?;
        let file =
            std::fs::File::open(&resolved).map_err(|e| format!("cannot read '{path}': {e}"))?;
        let mut data = Vec::new();
        file.take(self.max_file_bytes.saturating_add(1))
            .read_to_end(&mut data)
            .map_err(|e| format!("cannot read '{path}': {e}"))?;
        if data.len() as u64 > self.max_file_bytes {
            return Err(format!(
                "'{path}' grew past the {} byte limit while it was read",
                self.max_file_bytes
            ));
        }
        Ok((resolved, data))
    }

    /// Resolve a path to write: its directory must exist inside a root, its
    /// extension must match `kind`, and an existing entry there must be a
    /// regular file that resolves inside a root.
    ///
    /// Overwriting is decided by the caller, which knows whether the file is
    /// the document's own.
    ///
    /// # Errors
    ///
    /// Returns a message suitable for the model when any of those checks fails.
    pub fn resolve_output(&self, path: &str, kind: OutputKind) -> Result<PathBuf, String> {
        let candidate = self.anchor(path)?;
        let extension = candidate
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !kind.extensions().contains(&extension.as_str()) {
            return Err(format!(
                "'{path}' must end in .{}",
                kind.extensions().join(" or .")
            ));
        }
        let file_name = candidate
            .file_name()
            .ok_or_else(|| format!("'{path}' does not name a file"))?
            .to_owned();
        let parent = candidate.parent().unwrap_or_else(|| Path::new("/"));
        let parent = parent
            .canonicalize()
            .map_err(|e| format!("cannot write '{path}': its directory is unusable: {e}"))?;
        self.check_inside(&parent, path)?;
        let target = parent.join(file_name);
        match std::fs::symlink_metadata(&target) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let resolved = target
                    .canonicalize()
                    .map_err(|e| format!("cannot write '{path}': {e}"))?;
                self.check_inside(&resolved, path)?;
                if !resolved.is_file() {
                    return Err(format!("'{path}' is not a regular file"));
                }
                Ok(resolved)
            }
            Ok(meta) if !meta.is_file() => Err(format!("'{path}' is not a regular file")),
            _ => Ok(target),
        }
    }

    /// Join a relative path to the first root; refuse it when there is none.
    fn anchor(&self, path: &str) -> Result<PathBuf, String> {
        if path.trim().is_empty() {
            return Err("the path is empty".to_string());
        }
        let first = self.roots.first().ok_or_else(|| {
            format!(
                "file access is disabled: no usable directory is configured. Set {ROOTS_ENV} to \
                 the directories to use; the working directory is the default only when it is \
                 not the file-system root"
            )
        })?;
        let raw = Path::new(path);
        // `..` is resolved by canonicalization against the real file system, so
        // it is allowed only as long as the result stays inside a root.
        if raw.components().any(|c| matches!(c, Component::Prefix(_))) && !raw.is_absolute() {
            return Err(format!("'{path}' is not a usable path"));
        }
        Ok(if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            first.join(raw)
        })
    }

    fn check_inside(&self, resolved: &Path, original: &str) -> Result<(), String> {
        if self.roots.iter().any(|root| resolved.starts_with(root)) {
            Ok(())
        } else {
            Err(format!(
                "'{original}' is outside the directories this server may use ({}); set {ROOTS_ENV} to allow it",
                self.roots
                    .iter()
                    .map(|r| r.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        }
    }
}

fn env_number(name: &str) -> Option<u64> {
    let value = std::env::var(name).ok()?;
    match value.trim().parse::<u64>() {
        Ok(n) if n > 0 => Some(n),
        _ => {
            tracing::warn!(variable = name, value = %value, "ignoring a value that is not a positive integer");
            None
        }
    }
}

/// Write `bytes` to `target` through a temporary file in the same directory,
/// so a failed write never leaves a truncated document behind and a symbolic
/// link swapped in after the check is replaced rather than written through.
///
/// # Errors
///
/// Returns the I/O error as a message.
pub fn write_atomically(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = target.parent().unwrap_or_else(|| Path::new("."));
    let mut temp = tempfile_in(dir)?;
    std::io::Write::write_all(&mut temp.1, bytes)
        .and_then(|()| temp.1.sync_all())
        .map_err(|e| format!("cannot write '{}': {e}", target.display()))?;
    drop(temp.1);
    std::fs::rename(&temp.0, target).map_err(|e| {
        let _ = std::fs::remove_file(&temp.0);
        format!("cannot write '{}': {e}", target.display())
    })
}

fn tempfile_in(dir: &Path) -> Result<(PathBuf, std::fs::File), String> {
    for attempt in 0..16u32 {
        let name = format!(
            ".docx-mcp-{}-{}.tmp",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        );
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 15 => continue,
            Err(e) => return Err(format!("cannot write in '{}': {e}", dir.display())),
        }
    }
    Err(format!("cannot write in '{}'", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy_in(dir: &Path) -> FsPolicy {
        FsPolicy::new(vec![dir.to_path_buf()])
    }

    #[test]
    fn relative_paths_resolve_against_the_first_root() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.docx"), b"x").unwrap();
        let policy = policy_in(dir.path());
        let resolved = policy.resolve_input("a.docx").unwrap();
        assert_eq!(resolved, dir.path().canonicalize().unwrap().join("a.docx"));
    }

    #[test]
    fn dot_dot_cannot_leave_the_root() {
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("root");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(outer.path().join("secret.txt"), b"x").unwrap();
        let policy = policy_in(&root);
        let err = policy.resolve_input("../secret.txt").unwrap_err();
        assert!(err.contains("outside"), "{err}");
        let err = policy
            .resolve_output("../escape.docx", OutputKind::Docx)
            .unwrap_err();
        assert!(err.contains("outside"), "{err}");
    }

    #[test]
    fn absolute_paths_outside_the_roots_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("x.docx"), b"x").unwrap();
        let policy = policy_in(dir.path());
        let path = other.path().join("x.docx");
        assert!(policy.resolve_input(path.to_str().unwrap()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_out_of_the_root_is_refused_for_reading_and_writing() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("target.docx"), b"x").unwrap();
        std::os::unix::fs::symlink(
            other.path().join("target.docx"),
            dir.path().join("link.docx"),
        )
        .unwrap();
        std::os::unix::fs::symlink(other.path(), dir.path().join("linkdir")).unwrap();
        let policy = policy_in(dir.path());
        assert!(policy.resolve_input("link.docx").is_err());
        assert!(policy
            .resolve_output("link.docx", OutputKind::Docx)
            .is_err());
        assert!(policy
            .resolve_output("linkdir/new.docx", OutputKind::Docx)
            .is_err());
    }

    #[test]
    fn outputs_must_carry_the_right_extension() {
        let dir = tempfile::tempdir().unwrap();
        let policy = policy_in(dir.path());
        assert!(policy
            .resolve_output("notes.txt", OutputKind::Docx)
            .is_err());
        assert!(policy.resolve_output("page.pdf", OutputKind::Png).is_err());
        assert!(policy.resolve_output("page.PNG", OutputKind::Png).is_ok());
        assert!(policy.resolve_output("book.pdf", OutputKind::Pdf).is_ok());
    }

    #[test]
    fn files_past_the_size_limit_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("big.png"), vec![0u8; 2048]).unwrap();
        let mut policy = policy_in(dir.path());
        policy.max_file_bytes = 1024;
        let err = policy.read_input("big.png").unwrap_err();
        assert!(err.contains("limit"), "{err}");
    }

    #[test]
    fn a_directory_is_not_an_input() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let policy = policy_in(dir.path());
        assert!(policy.resolve_input("sub").is_err());
        assert!(policy.resolve_output("sub", OutputKind::Docx).is_err());
    }

    #[test]
    fn no_roots_means_no_file_access() {
        let policy = FsPolicy::new(vec![PathBuf::from("/does/not/exist/anywhere")]);
        let err = policy.resolve_input("a.docx").unwrap_err();
        assert!(err.contains("disabled"), "{err}");
    }

    #[test]
    fn writes_replace_the_file_whole() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("out.docx");
        std::fs::write(&target, b"old contents that are longer").unwrap();
        write_atomically(&target, b"new").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }
}
