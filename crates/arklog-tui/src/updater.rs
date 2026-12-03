use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::Duration,
};

use semver::Version;
use serde::Deserialize;
use tempfile::NamedTempFile;

#[derive(Clone, Copy, Debug)]
pub enum Platform {
    WindowsX64,
    MacX64,
    MacArm64,
    Unsupported,
}

impl Platform {
    pub fn current() -> Self {
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "x86_64") => Self::WindowsX64,
            ("macos", "x86_64") => Self::MacX64,
            ("macos", "aarch64") => Self::MacArm64,
            _ => Self::Unsupported,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    #[serde(rename = "browser_download_url")]
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Release {
    #[serde(rename = "tag_name")]
    pub version: String,
    pub assets: Vec<ReleaseAsset>,
}

pub struct GithubBackend {
    client: reqwest::blocking::Client,
    metadata_url: String,
    staged: Option<NamedTempFile>,
}

impl GithubBackend {
    pub fn new() -> io::Result<Self> {
        Self::with_endpoint("https://api.github.com/repos/liuhui-code/ArkLog/releases/latest")
    }

    /// Alternative release endpoint for controlled integrations; the CLI always uses GitHub.
    pub fn with_endpoint(metadata_url: &str) -> io::Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .user_agent(concat!("ArkLog/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(io::Error::other)?;
        Ok(Self {
            client,
            metadata_url: metadata_url.into(),
            staged: None,
        })
    }
}

impl UpdateBackend for GithubBackend {
    fn latest(&mut self) -> io::Result<Release> {
        #[derive(Deserialize)]
        struct Metadata {
            #[serde(flatten)]
            release: Release,
            #[serde(default)]
            draft: bool,
            #[serde(default)]
            prerelease: bool,
        }
        let response = self
            .client
            .get(&self.metadata_url)
            .send()
            .and_then(|response| response.error_for_status())
            .map_err(io::Error::other)?;
        let metadata: Metadata =
            serde_json::from_reader(response.take(1024 * 1024)).map_err(io::Error::other)?;
        if metadata.draft || metadata.prerelease {
            return Err(io::Error::other(
                "Latest release must be published and stable",
            ));
        }
        Ok(metadata.release)
    }

    fn download(&mut self, asset: &ReleaseAsset) -> io::Result<PathBuf> {
        self.staged = None;
        if asset.size == 0 {
            return Err(io::Error::other("Release asset is empty"));
        }
        let response = self
            .client
            .get(&asset.url)
            .send()
            .and_then(|response| response.error_for_status())
            .map_err(io::Error::other)?;
        let mut staged = NamedTempFile::new()?;
        let size = io::copy(
            &mut response.take(asset.size.saturating_add(1)),
            staged.as_file_mut(),
        )?;
        if size != asset.size {
            return Err(io::Error::other(format!(
                "Incomplete release asset: expected {} bytes, received {size}",
                asset.size
            )));
        }
        staged.as_file().sync_all()?;
        let path = staged.path().to_owned();
        self.staged = Some(staged);
        Ok(path)
    }

    fn replace(&mut self, staged: &Path) -> io::Result<()> {
        replace_current_executable(staged)
    }
}

pub fn replace_current_executable(staged: &Path) -> io::Result<()> {
    let target = std::env::current_exe()?;
    replace_with_backup(&target, staged, |path| self_replace::self_replace(path))
}

/// Protects an existing executable while a platform-specific installer replaces it.
/// If recovery is impossible, the error identifies the retained original backup.
pub fn replace_with_backup(
    target: &Path,
    staged: &Path,
    replace: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::other("Missing executable directory"))?;
    let mut backup = tempfile::Builder::new()
        .prefix(".arklog-backup-")
        .tempfile_in(parent)?;
    let mut original = File::open(target)?;
    io::copy(&mut original, backup.as_file_mut())?;
    backup
        .as_file()
        .set_permissions(original.metadata()?.permissions())?;
    backup.as_file().sync_all()?;
    drop(original);
    let (file, backup_path) = backup.keep().map_err(|error| error.error)?;
    drop(file);
    match replace(staged) {
        Ok(()) => {
            // Installation already succeeded; a cleanup failure must not report it as failed.
            let _ = fs::remove_file(&backup_path);
            Ok(())
        }
        Err(error) => {
            let unchanged = files_equal(target, &backup_path).unwrap_or(false);
            if !unchanged {
                if let Err(recovery) = fs::copy(&backup_path, target) {
                    return Err(io::Error::other(format!(
                        "Update failed ({error}); recovery failed ({recovery}); original executable backup: {}",
                        backup_path.display()
                    )));
                }
            }
            let _ = fs::remove_file(&backup_path);
            Err(io::Error::other(format!(
                "Update failed; original executable preserved: {error}"
            )))
        }
    }
}

fn files_equal(left: &Path, right: &Path) -> io::Result<bool> {
    let mut left = File::open(left)?;
    let mut right = File::open(right)?;
    if left.metadata()?.len() != right.metadata()?.len() {
        return Ok(false);
    }
    let mut a = [0; 8192];
    let mut b = [0; 8192];
    loop {
        let n = left.read(&mut a)?;
        right.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            return Ok(false);
        }
        if n == 0 {
            return Ok(true);
        }
    }
}

pub trait UpdateBackend {
    fn latest(&mut self) -> io::Result<Release>;
    fn download(&mut self, asset: &ReleaseAsset) -> io::Result<PathBuf>;
    fn replace(&mut self, staged: &Path) -> io::Result<()>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum UpdateOutcome {
    AlreadyLatest { current: String, latest: String },
    Updated { previous: String, version: String },
}

pub fn update(
    current_version: &str,
    platform: Platform,
    backend: &mut impl UpdateBackend,
) -> io::Result<UpdateOutcome> {
    if matches!(platform, Platform::Unsupported) {
        return Err(io::Error::other("Unsupported update platform"));
    }
    let current = Version::parse(current_version).map_err(io::Error::other)?;
    let release = backend.latest()?;
    let latest = Version::parse(
        release
            .version
            .strip_prefix('v')
            .unwrap_or(&release.version),
    )
    .map_err(io::Error::other)?;
    if !latest.pre.is_empty() {
        return Err(io::Error::other("Latest release is not a stable version"));
    }
    if !latest.cmp_precedence(&current).is_gt() {
        return Ok(UpdateOutcome::AlreadyLatest {
            current: current.to_string(),
            latest: latest.to_string(),
        });
    }
    let name = match platform {
        Platform::WindowsX64 => "ArkLog-windows-x86_64.exe",
        Platform::MacX64 => "ArkLog-macos-x86_64",
        Platform::MacArm64 => "ArkLog-macos-aarch64",
        Platform::Unsupported => return Err(io::Error::other("Unsupported update platform")),
    };
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == name)
        .ok_or_else(|| io::Error::other(format!("Release is missing {name}")))?;
    let staged = backend.download(asset)?;
    backend.replace(&staged)?;
    Ok(UpdateOutcome::Updated {
        previous: current.to_string(),
        version: latest.to_string(),
    })
}
