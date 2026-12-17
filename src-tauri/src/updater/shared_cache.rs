use super::game_client::{check_game_idle, ensure_real_path};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const NAME: &str = "Gamfs_BrownDust II";
const INVALID: &str = "invalid";
type Result<T> = std::result::Result<T, String>;

fn paths(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let parent = root.parent().ok_or(INVALID)?;
    let drive = parent.ancestors().last().ok_or(INVALID)?;
    Ok((drive.join(NAME), parent.join(NAME)))
}

fn present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(INVALID.into()),
    }
}

fn plain(path: &Path) -> Result<()> {
    ensure_real_path(path).map_err(|_| INVALID.to_owned())?;
    if !path.is_dir() {
        return Err(INVALID.into());
    }
    Ok(())
}

// The game always opens the drive-root entry. Only resolve this single junction.
// All bundle and staging paths still go through the normal real-path checks.
pub fn location(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let (entry, default) = paths(root)?;
    resolve(entry, default)
}

fn resolve(entry: PathBuf, default: PathBuf) -> Result<(PathBuf, PathBuf)> {
    if !present(&entry)? {
        return Ok((default.clone(), default));
    }
    let active = if let Ok(link) = fs::read_link(&entry) {
        let s = link.to_str().ok_or(INVALID)?;
        let target = PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(s));
        if !target.is_absolute() || target.file_name() != Some(NAME.as_ref()) || !local(&target) {
            return Err(INVALID.into());
        }
        target
    } else {
        entry
    };
    plain(&active)?;
    Ok((active, default))
}

fn local(path: &Path) -> bool {
    matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
}

#[cfg(windows)]
fn junction(entry: &Path, dst: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    let windows = std::env::var_os("SystemRoot").ok_or("io")?;
    let status = std::process::Command::new(PathBuf::from(windows).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .creation_flags(0x08000000)
        .args(["-NoProfile","-NonInteractive","-Command",
            "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:BD2_ENTRY -Target $env:BD2_TARGET | Out-Null"])
        .env("BD2_ENTRY",entry).env("BD2_TARGET",dst).status().map_err(|_|"io")?;
    if !status.success() {
        return Err("io".into());
    }
    Ok(())
}
#[cfg(not(windows))]
fn junction(_: &Path, _: &Path) -> Result<()> {
    Err(INVALID.into())
}

fn copy_tree(src: &Path, dst: &Path, depth: u8) -> io::Result<()> {
    use std::io::Read;
    if depth > 8 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if depth > 0 {
        fs::create_dir(dst)?;
    }
    for item in fs::read_dir(src)? {
        let item = item?;
        let from = item.path();
        let to = dst.join(item.file_name());
        ensure_real_path(&from).map_err(io::Error::other)?;
        let ty = item.file_type()?;
        if ty.is_dir() {
            copy_tree(&from, &to, depth + 1)?;
        } else if ty.is_file() {
            let mut input = fs::File::open(&from)?;
            let mut output = fs::File::create_new(&to)?;
            io::copy(&mut input, &mut output)?;
            drop(output);
            let mut original = fs::File::open(&from)?;
            let mut copied = fs::File::open(&to)?;
            let mut a = vec![0; 131072];
            let mut b = vec![0; 131072];
            loop {
                let n = original.read(&mut a)?;
                if n == 0 {
                    break;
                }
                copied.read_exact(&mut b[..n])?;
                if a[..n] != b[..n] {
                    return Err(io::ErrorKind::InvalidData.into());
                }
            }
            if copied.read(&mut b)? != 0 {
                return Err(io::ErrorKind::InvalidData.into());
            }
        } else {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(())
}

// Windows indexers can briefly hold a newly written directory open.
fn move_dir(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    for attempt in 0..=8 {
        match fs::rename(from.as_ref(), to.as_ref()) {
            Err(e) if attempt < 8 && matches!(e.raw_os_error(), Some(5 | 32)) => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            result => return result,
        }
    }
    unreachable!()
}

pub fn change(root: &Path, parent: Option<PathBuf>) -> Result<Option<PathBuf>> {
    let (entry, default) = paths(root)?;
    change_at(entry, default, parent, check_game_idle)
}
fn change_at(
    entry: PathBuf,
    default: PathBuf,
    parent: Option<PathBuf>,
    idle: impl Fn() -> Result<()>,
) -> Result<Option<PathBuf>> {
    let base = parent.unwrap_or_else(|| default.parent().unwrap().to_owned());
    if !base.is_absolute()
        || !local(&base)
        || base
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(INVALID.into());
    }
    plain(&base)?;
    let dst = if base.file_name() == Some(NAME.as_ref()) {
        base
    } else {
        base.join(NAME)
    };
    let (src, _) = resolve(entry.clone(), default.clone())?;
    let exists = present(&entry)?;
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    if exists && lower(&src) == lower(&dst) {
        return Ok(None);
    }
    if lower(&dst).starts_with(lower(&entry)) || (exists && lower(&dst).starts_with(lower(&src))) {
        return Err(INVALID.into());
    }
    idle().map_err(|_| "busy")?;
    if present(&dst)? {
        plain(&dst)?;
        if fs::read_dir(&dst).map_err(|_| "io")?.next().is_some() {
            return Err("occupied".into());
        }
        fs::remove_dir(&dst).map_err(|_| "io")?;
    }
    let linked = exists && entry != src;
    let cross = exists && lower(&src).components().next() != lower(&dst).components().next();
    let backup = src.with_extension(format!("backup-{}", std::process::id()));
    let old = entry.with_extension(format!("previous-{}", std::process::id()));
    if present(&old)? || present(&backup)? {
        return Err("occupied".into());
    }
    // Keep ownership of the newly created destination until the switch succeeds.
    // The guard cleans up only our copy if verification or relinking fails.
    let copy = if cross {
        let target = tempfile::Builder::new()
            .prefix(NAME)
            .rand_bytes(0)
            .tempdir_in(dst.parent().ok_or(INVALID)?)
            .map_err(|_| "io")?;
        if target.path() != dst {
            return Err("invalid".into());
        }
        copy_tree(&src, &dst, 0).map_err(|_| "io")?;
        idle().map_err(|_| "busy")?;
        Some(target)
    } else {
        None
    };
    let moved = if cross { &backup } else { &dst };
    if exists {
        move_dir(&src, moved).map_err(|_| "io")?;
    } else {
        fs::create_dir(&dst).map_err(|_| "io")?;
    }
    let switch = || -> Result<()> {
        if linked {
            move_dir(&entry, &old).map_err(|_| "io")?;
        }
        junction(&entry, &dst)?;
        if resolve(entry.clone(), default.clone())?.0 != dst {
            return Err("io".into());
        }
        Ok(())
    };
    if switch().is_err() {
        if fs::read_link(&entry).is_ok() && (!linked || present(&old)?) {
            fs::remove_dir(&entry).map_err(|_| "rollback")?;
        }
        if exists {
            move_dir(moved, &src).map_err(|_| "rollback")?;
        }
        if linked && present(&old)? {
            move_dir(old, entry).map_err(|_| "rollback")?;
        }
        if !exists {
            let _ = fs::remove_dir(dst);
        }
        return Err("io".into());
    }
    if linked {
        let _ = fs::remove_dir(old);
    }
    if let Some(target) = copy {
        let _ = target.keep();
    }
    Ok(cross.then_some(backup))
}

pub fn configured(root: &Path) -> Result<bool> {
    present(&paths(root)?.0)
}

pub fn prepare(root: &Path) -> Result<PathBuf> {
    let (entry, _) = paths(root)?;
    if !present(&entry)? {
        change(root, None)?;
    }
    Ok(location(root)?.0)
}

#[cfg(all(windows, test))]
mod tests {
    use super::*;
    #[test]
    fn new_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let entry = tmp.path().join(NAME);
        let default = tmp.path().join("Game").join(NAME);
        fs::create_dir(default.parent().unwrap()).unwrap();
        assert!(change_at(entry.clone(), default.clone(), None, || Err("busy".into())).is_err());
        assert!(!entry.exists());
        change_at(entry.clone(), default.clone(), None, || Ok(())).unwrap();
        assert_eq!(resolve(entry.clone(), default.clone()).unwrap().0, default);
        fs::remove_dir(entry).unwrap();
    }
    #[test]
    #[ignore = "requires BD2_TEST_DRIVE on another volume"]
    fn cross_drive() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir_in(std::env::var_os("BD2_TEST_DRIVE").unwrap()).unwrap();
        let entry = tmp.path().join(NAME);
        let default = tmp.path().join("Game").join(NAME);
        fs::create_dir_all(entry.join("bundle")).unwrap();
        let bytes = vec![37u8; 300000];
        fs::write(entry.join("bundle/data"), &bytes).unwrap();
        let backup = change_at(
            entry.clone(),
            default,
            Some(target.path().to_owned()),
            || Ok(()),
        )
        .unwrap()
        .unwrap();
        for path in [&entry, &backup, &target.path().join(NAME)] {
            assert_eq!(fs::read(path.join("bundle/data")).unwrap(), bytes);
        }
        fs::remove_dir(entry).unwrap();
    }
    #[test]
    fn migrate_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let entry = tmp.path().join(NAME);
        let default = tmp.path().join("Game").join(NAME);
        let custom = tmp.path().join("测试 Cache");
        fs::create_dir(&custom).unwrap();
        fs::create_dir(default.parent().unwrap()).unwrap();
        fs::create_dir(&entry).unwrap();
        fs::write(entry.join("__info"), b"test").unwrap();
        let switch = |p| change_at(entry.clone(), default.clone(), p, || Ok(()));
        switch(None).unwrap();
        assert_eq!(fs::read(default.join("__info")).unwrap(), b"test");
        assert!(switch(Some(default.clone().join(".."))).is_err());
        switch(Some(custom.clone())).unwrap();
        assert_eq!(fs::read(entry.join("__info")).unwrap(), b"test");
        assert!(custom.join(NAME).join("__info").is_file());
        fs::create_dir(&default).unwrap();
        fs::write(default.join("keep"), b"keep").unwrap();
        assert!(switch(None).is_err());
        assert_eq!(fs::read(default.join("keep")).unwrap(), b"keep");
        fs::remove_dir(entry).unwrap();
    }
}
