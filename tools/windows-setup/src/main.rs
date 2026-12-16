use std::env;
use std::fmt;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const RELEASES_LATEST_BASE: &str =
    "https://github.com/NIKIRIKI7/CodeContext/releases/latest/download";
const MIN_EXECUTABLE_BYTES: u64 = 65_536;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetupTarget {
    WindowsX64,
    WindowsArm64,
}

impl SetupTarget {
    fn parse(raw: &str) -> Result<Self, SetupError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "windows-x64" | "x64" | "x86_64" | "amd64" => Ok(Self::WindowsX64),
            "windows-arm64" | "arm64" | "aarch64" => Ok(Self::WindowsArm64),
            _ => Err(SetupError::Usage(format!(
                "unknown target `{raw}` (expected `windows-x64` or `windows-arm64`)"
            ))),
        }
    }

    const fn slug(self) -> &'static str {
        match self {
            Self::WindowsX64 => "windows-x64",
            Self::WindowsArm64 => "windows-arm64",
        }
    }

    fn asset_name(self) -> String {
        format!("codecontext-{}.exe", self.slug())
    }

    fn download_url(self) -> String {
        format!("{RELEASES_LATEST_BASE}/{}", self.asset_name())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SetupError {
    Usage(String),
    UnsupportedOs(String),
    UnsupportedArch(String),
    Download(String),
    InvalidDownload(String),
    Storage(String),
}

impl fmt::Display for SetupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(msg) => write!(f, "invalid arguments: {msg}"),
            Self::UnsupportedOs(os) => write!(
                f,
                "unsupported operating system `{os}`: this setup executable supports Windows only"
            ),
            Self::UnsupportedArch(arch) => write!(
                f,
                "unsupported CPU architecture `{arch}`: no CodeContext Windows build is available for it"
            ),
            Self::Download(msg) => write!(f, "failed to download CodeContext: {msg}"),
            Self::InvalidDownload(msg) => write!(f, "downloaded file is invalid: {msg}"),
            Self::Storage(msg) => write!(f, "failed to prepare output directory: {msg}"),
        }
    }
}

impl std::error::Error for SetupError {}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct SetupOptions {
    target: Option<SetupTarget>,
    output_dir: Option<PathBuf>,
    dry_run: bool,
    show_help: bool,
    show_version: bool,
}

fn parse_args<I>(args: I) -> Result<SetupOptions, SetupError>
where
    I: IntoIterator<Item = String>,
{
    let mut opts = SetupOptions::default();
    let mut iter = args.into_iter();
    let _program = iter.next();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => opts.show_help = true,
            "-V" | "--version" => opts.show_version = true,
            "--dry-run" => opts.dry_run = true,
            "--target" => {
                let raw = iter.next().ok_or_else(|| {
                    SetupError::Usage(String::from("`--target` requires a value"))
                })?;
                opts.target = Some(SetupTarget::parse(&raw)?);
            }
            "-o" | "--output-dir" => {
                let raw = iter.next().ok_or_else(|| {
                    SetupError::Usage(String::from("`--output-dir` requires a value"))
                })?;
                if raw.trim().is_empty() {
                    return Err(SetupError::Usage(String::from(
                        "`--output-dir` requires a non-empty path",
                    )));
                }
                opts.output_dir = Some(PathBuf::from(raw));
            }
            other => {
                return Err(SetupError::Usage(format!("unexpected argument `{other}`")));
            }
        }
    }
    Ok(opts)
}

fn detect_target(os: &str, arch: &str) -> Result<SetupTarget, SetupError> {
    if !os.eq_ignore_ascii_case("windows") {
        return Err(SetupError::UnsupportedOs(os.to_owned()));
    }
    match arch.trim().to_ascii_lowercase().as_str() {
        "x86_64" | "amd64" | "x64" => Ok(SetupTarget::WindowsX64),
        "aarch64" | "arm64" => Ok(SetupTarget::WindowsArm64),
        other => Err(SetupError::UnsupportedArch(other.to_owned())),
    }
}

fn current_target() -> Result<SetupTarget, SetupError> {
    detect_target(env::consts::OS, env::consts::ARCH)
}

fn resolve_target(opts: &SetupOptions) -> Result<SetupTarget, SetupError> {
    match opts.target {
        Some(target) => Ok(target),
        None => current_target(),
    }
}

fn destination_path(opts: &SetupOptions) -> PathBuf {
    let base = opts
        .output_dir
        .clone()
        .or_else(|| env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("codecontext.exe")
}

fn has_pe_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(b"MZ")
}

fn validate_downloaded_file(path: &Path) -> Result<(), SetupError> {
    let meta = fs::metadata(path).map_err(|e| {
        SetupError::InvalidDownload(format!("cannot read `{}`: {e}", path.display()))
    })?;
    if !meta.is_file() {
        return Err(SetupError::InvalidDownload(format!("`{}` is not a file", path.display())));
    }
    if meta.len() < MIN_EXECUTABLE_BYTES {
        return Err(SetupError::InvalidDownload(format!(
            "`{}` is only {} bytes (expected at least {MIN_EXECUTABLE_BYTES})",
            path.display(),
            meta.len()
        )));
    }
    let mut header = [0_u8; 2];
    let mut file = fs::File::open(path).map_err(|e| {
        SetupError::InvalidDownload(format!("cannot open `{}`: {e}", path.display()))
    })?;
    file.read_exact(&mut header)
        .map_err(|e| SetupError::InvalidDownload(format!("cannot read header: {e}")))?;
    if !has_pe_magic(&header) {
        return Err(SetupError::InvalidDownload(String::from(
            "file does not start with a Windows PE (`MZ`) header",
        )));
    }
    Ok(())
}

fn download_file(url: &str, dest: &Path) -> Result<(), SetupError> {
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(dir) = parent {
        fs::create_dir_all(dir)
            .map_err(|e| SetupError::Storage(format!("cannot create `{}`: {e}", dir.display())))?;
    }

    let part = dest.with_extension("exe.part");
    if part.exists() {
        let _ = fs::remove_file(&part);
    }

    let curl_result = run_curl(url, &part);
    if curl_result.is_err() {
        let _ = fs::remove_file(&part);
        run_powershell_download(url, &part)?;
    }

    validate_downloaded_file(&part)?;
    if dest.exists() {
        fs::remove_file(dest).map_err(|e| {
            SetupError::Storage(format!("cannot replace `{}`: {e}", dest.display()))
        })?;
    }
    fs::rename(&part, dest).map_err(|e| {
        SetupError::Storage(format!("cannot move downloaded file to `{}`: {e}", dest.display()))
    })?;
    Ok(())
}

fn run_curl(url: &str, dest: &Path) -> Result<(), String> {
    let dest_str = dest.to_string_lossy();
    let output = Command::new("curl.exe")
        .args([
            "-fsSL",
            "--connect-timeout",
            "10",
            "--max-time",
            "300",
            "--retry",
            "2",
            "-H",
            "User-Agent: CodeContext-Windows-Setup",
            "-o",
            &dest_str,
            url,
        ])
        .output()
        .map_err(|e| format!("cannot start curl.exe: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("curl exited with {}", output.status)
        } else {
            format!("curl exited with {}: {detail}", output.status)
        });
    }
    Ok(())
}

fn run_powershell_download(url: &str, dest: &Path) -> Result<(), SetupError> {
    let script = "$ErrorActionPreference='Stop'; \
        $ProgressPreference='SilentlyContinue'; \
        Invoke-WebRequest -UseBasicParsing \
        -Uri $env:CODECONTEXT_SETUP_URL \
        -OutFile $env:CODECONTEXT_SETUP_DEST";
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .env("CODECONTEXT_SETUP_URL", url)
        .env("CODECONTEXT_SETUP_DEST", dest)
        .output()
        .map_err(|e| SetupError::Download(format!("cannot start PowerShell fallback: {e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        return Err(SetupError::Download(if detail.is_empty() {
            format!("PowerShell download exited with {}", output.status)
        } else {
            format!("PowerShell download exited with {}: {detail}", output.status)
        }));
    }
    Ok(())
}

fn print_help() {
    println!("CodeContext Universal Windows Setup v{}", env!("CARGO_PKG_VERSION"));
    println!();
    println!("Detects the Windows CPU architecture and downloads the matching");
    println!("CodeContext release binary from GitHub Releases.");
    println!();
    println!("USAGE:");
    println!("    codecontext-setup-windows.exe [OPTIONS]");
    println!();
    println!("OPTIONS:");
    println!(
        "    -o, --output-dir <DIR>   Directory to save codecontext.exe (default: current directory)"
    );
    println!("        --target <SLUG>      Force target: windows-x64 or windows-arm64");
    println!("        --dry-run            Print target and download URL without downloading");
    println!("    -h, --help               Print this help");
    println!("    -V, --version            Print version");
}

fn run() -> Result<(), SetupError> {
    let opts = parse_args(env::args())?;
    if opts.show_help {
        print_help();
        return Ok(());
    }
    if opts.show_version {
        println!("codecontext-setup-windows {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let target = resolve_target(&opts)?;
    let url = target.download_url();
    let dest = destination_path(&opts);

    println!("CodeContext Universal Windows Setup v{}", env!("CARGO_PKG_VERSION"));
    println!("Detected target : {}", target.slug());
    println!("Release asset   : {}", target.asset_name());
    println!("Download URL    : {url}");
    println!("Destination     : {}", dest.display());

    if opts.dry_run {
        println!("Dry run: no files were downloaded.");
        return Ok(());
    }

    println!("Downloading CodeContext...");
    download_file(&url, &dest).map_err(|err| match err {
        SetupError::Download(msg) => {
            SetupError::Download(format!("{msg} (URL: {url}; target: {})", target.slug()))
        }
        other => other,
    })?;
    println!("Downloaded and verified PE executable: {}", dest.display());
    println!(
        "Run `{}` to launch CodeContext, or `{} --self-install` to install it.",
        dest.display(),
        dest.display()
    );
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Error: {err}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn detects_supported_windows_targets_case_insensitively() {
        assert_eq!(detect_target("windows", "x86_64"), Ok(SetupTarget::WindowsX64));
        assert_eq!(detect_target("Windows", "AMD64"), Ok(SetupTarget::WindowsX64));
        assert_eq!(detect_target("WINDOWS", "x64"), Ok(SetupTarget::WindowsX64));
        assert_eq!(detect_target("windows", "aarch64"), Ok(SetupTarget::WindowsArm64));
        assert_eq!(detect_target("windows", "arm64"), Ok(SetupTarget::WindowsArm64));
    }

    #[test]
    fn rejects_non_windows_os_and_unknown_architectures() {
        assert!(matches!(detect_target("linux", "x86_64"), Err(SetupError::UnsupportedOs(_))));
        assert!(matches!(detect_target("macos", "aarch64"), Err(SetupError::UnsupportedOs(_))));
        assert!(matches!(detect_target("windows", "riscv64"), Err(SetupError::UnsupportedArch(_))));
    }

    #[test]
    fn maps_targets_to_clean_assets_and_urls() {
        assert_eq!(SetupTarget::WindowsX64.slug(), "windows-x64");
        assert_eq!(SetupTarget::WindowsArm64.slug(), "windows-arm64");
        assert_eq!(SetupTarget::WindowsX64.asset_name(), "codecontext-windows-x64.exe");
        assert_eq!(SetupTarget::WindowsArm64.asset_name(), "codecontext-windows-arm64.exe");
        assert_eq!(
            SetupTarget::WindowsX64.download_url(),
            "https://github.com/NIKIRIKI7/CodeContext/releases/latest/download/codecontext-windows-x64.exe"
        );
        assert_eq!(
            SetupTarget::WindowsArm64.download_url(),
            "https://github.com/NIKIRIKI7/CodeContext/releases/latest/download/codecontext-windows-arm64.exe"
        );
    }

    #[test]
    fn parses_cli_flags_and_output_dir() {
        let opts = parse_args(args(&[
            "setup.exe",
            "--target",
            "windows-arm64",
            "--output-dir",
            "C:\\Temp\\CC",
            "--dry-run",
        ]))
        .expect("valid args");
        assert_eq!(opts.target, Some(SetupTarget::WindowsArm64));
        assert_eq!(opts.output_dir, Some(PathBuf::from("C:\\Temp\\CC")));
        assert!(opts.dry_run);

        let help = parse_args(args(&["setup.exe", "--help"])).expect("help args");
        assert!(help.show_help);
        let version = parse_args(args(&["setup.exe", "-V"])).expect("version args");
        assert!(version.show_version);
    }

    #[test]
    fn rejects_invalid_cli_arguments() {
        assert!(matches!(parse_args(args(&["setup.exe", "--unknown"])), Err(SetupError::Usage(_))));
        assert!(matches!(parse_args(args(&["setup.exe", "--target"])), Err(SetupError::Usage(_))));
        assert!(matches!(
            parse_args(args(&["setup.exe", "--output-dir"])),
            Err(SetupError::Usage(_))
        ));
        assert!(matches!(
            parse_args(args(&["setup.exe", "--target", "plan9"])),
            Err(SetupError::Usage(_))
        ));
        assert!(matches!(
            parse_args(args(&["setup.exe", "--output-dir", "   "])),
            Err(SetupError::Usage(_))
        ));
    }

    #[test]
    fn destination_defaults_to_codecontext_exe_in_output_dir() {
        let opts = SetupOptions {
            output_dir: Some(PathBuf::from("C:\\Users\\demo\\Downloads")),
            ..SetupOptions::default()
        };
        assert_eq!(
            destination_path(&opts),
            PathBuf::from("C:\\Users\\demo\\Downloads").join("codecontext.exe")
        );
    }

    #[test]
    fn validates_pe_magic_helper() {
        assert!(has_pe_magic(b"MZ\x90\x00"));
        assert!(!has_pe_magic(b"PK\x03\x04"));
        assert!(!has_pe_magic(b"M"));
    }
}
