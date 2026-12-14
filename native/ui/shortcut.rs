//! Optional per-user Start shortcut. Never edit a pinned shortcut or an unrelated .lnk.
use super::shell;
use crate::{
    store::{plain, write},
    windows::wide,
};
use ::windows::{
    core::{Interface, PCWSTR},
    Win32::{Foundation::RPC_E_CHANGED_MODE, System::Com::*, UI::Shell::*},
};
use anyhow::{ensure, Context, Result};
use eframe::egui::IconData;
use std::{
    ffi::OsString,
    fs,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    ptr::null_mut,
};

const DESCRIPTION: &str = "ByPass · состояние подключения";
struct Apartment(bool);
impl Apartment {
    fn enter() -> Result<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr != RPC_E_CHANGED_MODE {
            hr.ok()?;
        }
        Ok(Self(hr.is_ok()))
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub(super) struct Shortcut {
    path: PathBuf,
    target: PathBuf,
    active_icon: PathBuf,
    icon: IconData,
    pub enabled: bool,
    online: bool,
}
fn string(buf: &[u16]) -> OsString {
    OsString::from_wide(&buf[..buf.iter().position(|v| *v == 0).unwrap_or(buf.len())])
}
impl Shortcut {
    pub fn new(icon: &IconData) -> Result<Self> {
        let programs = unsafe {
            let path = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None)?;
            let folder = OsString::from_wide(path.as_wide());
            CoTaskMemFree(Some(path.0.cast()));
            PathBuf::from(folder)
        };
        Self::at(&programs, std::env::current_exe()?, icon)
    }
    fn at(programs: &Path, target: PathBuf, icon: &IconData) -> Result<Self> {
        let mut this = Self {
            path: programs.join("ByPass (статус).lnk"),
            active_icon: target
                .parent()
                .context("Нет папки приложения")?
                .join("data/ByPass-online.ico"),
            target,
            icon: icon.clone(),
            enabled: false,
            online: false,
        };
        if this.path.try_exists()? {
            let _apt = Apartment::enter()?;
            if let Ok(link) = this.open(false) {
                this.enabled = true;
                let mut buf = vec![0; 32768];
                unsafe {
                    link.GetIconLocation(&mut buf, &mut 0)?;
                }
                this.online = string(&buf) == this.active_icon;
            }
        }
        Ok(this)
    }
    fn open(&self, create: bool) -> Result<IShellLinkW> {
        plain(&self.path)?;
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            if create {
                ensure!(
                    !self.path.try_exists()?,
                    "В «Пуске» уже есть одноимённый ярлык. Он сохранён."
                );
                link.SetPath(PCWSTR(wide(&self.target).as_ptr()))?;
                link.SetWorkingDirectory(PCWSTR(wide(self.target.parent().unwrap()).as_ptr()))?;
                link.SetDescription(PCWSTR(wide(DESCRIPTION).as_ptr()))?;
            } else {
                link.cast::<IPersistFile>()?
                    .Load(PCWSTR(wide(&self.path).as_ptr()), STGM_READ)?;
                let mut target = vec![0; 32768];
                let mut description = [0; 256];
                let mut args = [0; 256];
                link.GetPath(&mut target, null_mut(), SLGP_RAWPATH.0 as _)?;
                link.GetDescription(&mut description)?;
                link.GetArguments(&mut args)?;
                ensure!(
                    string(&target) == self.target
                        && string(&description) == DESCRIPTION
                        && args[0] == 0,
                    "Ярлык изменён. ByPass не будет его перезаписывать."
                );
            }
            Ok(link)
        }
    }
    fn save(&mut self, create: bool, online: bool) -> Result<()> {
        let _apt = Apartment::enter()?;
        let link = self.open(create)?;
        let icon = if online {
            // Single 128px PNG image in an ICONDIR with one entry.
            let png = shell::png(&self.icon)?;
            let mut ico = vec![0, 0, 1, 0, 1, 0, 128, 128, 0, 0, 1, 0, 32, 0];
            ico.extend((png.len() as u32).to_le_bytes());
            ico.extend(22u32.to_le_bytes());
            ico.extend(png);
            plain(&self.active_icon)?;
            if !self.active_icon.try_exists()?
                || crate::store::read(&self.active_icon, 256 * 1024)? != ico
            {
                write(&self.active_icon, &ico)?;
            }
            &self.active_icon
        } else {
            &self.target
        };
        unsafe {
            link.SetIconLocation(PCWSTR(wide(icon).as_ptr()), 0)?;
            link.cast::<IPersistFile>()?
                .Save(PCWSTR(wide(&self.path).as_ptr()), true)?;
        }
        self.notify(if create {
            SHCNE_CREATE
        } else {
            SHCNE_UPDATEITEM
        });
        self.enabled = true;
        self.online = online;
        Ok(())
    }
    fn notify(&self, event: SHCNE_ID) {
        unsafe {
            SHChangeNotify(
                event,
                SHCNF_PATHW,
                Some(wide(&self.path).as_ptr().cast()),
                None,
            );
        }
    }
    pub fn toggle(&mut self, online: bool) -> Result<()> {
        if !self.enabled {
            return self.save(true, online);
        }
        let _apt = Apartment::enter()?;
        self.open(false)?;
        fs::remove_file(&self.path)?;
        self.notify(SHCNE_DELETE);
        self.enabled = false;
        Ok(())
    }
    pub fn update(&mut self, online: bool) -> Result<()> {
        if self.enabled && self.online != online {
            if let Err(e) = self.save(false, online) {
                self.enabled = false;
                return Err(e);
            }
        }
        Ok(())
    }
}
impl Drop for Shortcut {
    fn drop(&mut self) {
        let _ = self.update(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_own_shortcut() -> Result<()> {
        let folder = crate::test_dir();
        let image = shell::bears(eframe::icon_data::from_png_bytes(crate::intro::BEAR)?);
        let target = folder.join("ByPass.exe");
        fs::write(&target, b"fixture")?;
        let mut item = Shortcut::at(&folder, target.clone(), &image[1])?;
        item.toggle(false)?;
        item.update(true)?;
        assert!(item.active_icon.is_file());
        let mut restored = Shortcut::at(&folder, target.clone(), &image[1])?;
        assert!(restored.enabled && restored.online);
        restored.update(false)?;
        assert!(!Shortcut::at(&folder, target, &image[1])?.online);
        restored.toggle(false)?;
        fs::write(&item.path, b"other")?;
        assert!(item.update(false).is_err());
        assert!(item.toggle(false).is_err());
        assert_eq!(fs::read(&item.path)?, b"other");
        fs::remove_dir_all(folder)?;
        Ok(())
    }
}
