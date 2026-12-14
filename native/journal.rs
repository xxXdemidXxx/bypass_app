use crate::{
    store::{self, Settings, VERSION},
    windows::wide,
};
use anyhow::{ensure, Result};
use std::{collections::VecDeque, ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
use windows_sys::Win32::{
    System::SystemInformation::GetLocalTime,
    UI::{Controls::Dialogs::*, WindowsAndMessaging::*},
};

pub const SUPPORT: &str = "demidworks.info@gmail.com";
const MAX_ROWS: usize = 2048;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_ENTRY: usize = 32 * 1024;

#[derive(Clone)]
pub struct Entry {
    pub time: String,
    pub text: String,
    pub summary: String,
    pub error: bool,
}
fn now() -> String {
    let mut t = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}
fn masked(text: &str, profile: &str) -> String {
    if profile.is_empty() {
        return text.to_owned();
    }
    let mut body = String::with_capacity(text.len());
    let mut start = 0;
    let needle = profile.replace('\\', "/").to_ascii_lowercase();
    for (pos, _) in text
        .replace('\\', "/")
        .to_ascii_lowercase()
        .match_indices(&needle)
    {
        body.push_str(&text[start..pos]);
        body.push_str("%USERPROFILE%");
        start = pos + needle.len();
    }
    body.push_str(&text[start..]);
    body
}

#[derive(Default)]
pub struct Journal {
    pub entries: VecDeque<Entry>,
    bytes: usize,
    pub errors: usize,
    pub only_errors: bool,
    pub selected: Option<Entry>,
    pub feedback: String,
    pub dropped: usize,
}
impl Journal {
    pub fn clean(text: &str) -> String {
        masked(text, &std::env::var("USERPROFILE").unwrap_or_default())
    }
    pub fn push(&mut self, mut text: String, error: bool) {
        if text.len() > MAX_ENTRY {
            let mut end = MAX_ENTRY - 3;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            text.push('…');
            text.shrink_to_fit();
        }
        let summary = String::from_iter(
            text.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(240),
        );
        self.bytes += text.len();
        self.errors += error as usize;
        self.entries.push_front(Entry {
            time: now(),
            text,
            summary,
            error,
        });
        while self.entries.len() > MAX_ROWS || self.bytes > MAX_BYTES {
            if let Some(old) = self.entries.pop_back() {
                self.bytes -= old.text.len();
                self.errors -= old.error as usize;
                self.dropped += 1;
            }
        }
    }
    pub fn report(&self, s: &Settings, core: &str, connected: bool) -> String {
        let profile = std::env::var("USERPROFILE").unwrap_or_default();
        let strategy = if s.proxy() {
            &s.proxy_strategy
        } else {
            &s.strategy
        };
        let on = |value| if value { "да" } else { "нет" };
        let mut body=format!("ByPass — журнал для поддержки\r\nСоздан {}\r\nByPass {VERSION} · Windows x64\r\nДвижок {} · zapret {core}\r\nСтратегия {strategy}\r\nПодключено {}\r\nАвтозапуск {}\r\nАвтоустановка приложения {} · ядра {}\r\n\r\n",now(),s.backend,on(connected),on(s.start_with_windows),on(s.auto_install_shell),on(s.auto_install_core));
        if self.dropped > 0 {
            body.push_str(&format!(
                "Ранних записей вне журнала — {}\r\n",
                self.dropped
            ));
        }
        for e in self.entries.iter().rev() {
            body.push_str(&e.time);
            body.push_str(if e.error { "  [Ошибка]  " } else { "  " });
            body.push_str(&e.text.replace("\r\n", "\n").replace('\n', "\r\n"));
            body.push_str("\r\n");
        }
        masked(&body, &profile)
    }
}
pub fn save(report: &str) -> Result<bool> {
    let mut file = vec![0u16; 32768];
    let name = wide(format!("ByPass-log-{}.txt", now().replace([' ', ':'], "-")));
    file[..name.len()].copy_from_slice(&name);
    let filter = wide("Текстовый журнал (*.txt)\0*.txt\0");
    let title = wide("Сохранить журнал ByPass");
    let ext = wide("txt");
    // All buffers outlive the modal Windows dialog. Cancellation writes nothing.
    unsafe {
        let mut dialog: OPENFILENAMEW = std::mem::zeroed();
        dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        let window = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        if pid == std::process::id() {
            dialog.hwndOwner = window;
        }
        dialog.lpstrTitle = title.as_ptr();
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrFile = file.as_mut_ptr();
        dialog.nMaxFile = file.len() as u32;
        dialog.lpstrDefExt = ext.as_ptr();
        dialog.Flags = OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST;
        if GetSaveFileNameW(&mut dialog) == 0 {
            let code = CommDlgExtendedError();
            ensure!(code == 0, "Не удалось открыть окно сохранения ({code})");
            return Ok(false);
        }
    }
    let len = file.iter().position(|v| *v == 0).unwrap_or(file.len());
    let path = PathBuf::from(OsString::from_wide(&file[..len]));
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("txt")),
        "Выберите файл .txt"
    );
    store::write(&path, format!("\u{feff}{report}").as_bytes())?;
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_session() {
        let mut log = Journal::default();
        for n in 0..10_000 {
            log.push(format!("Запись {n}"), n % 2 == 0);
        }
        assert_eq!(log.entries.len(), MAX_ROWS);
        assert_eq!(log.errors, MAX_ROWS / 2);
        assert_eq!(log.dropped, 10000 - MAX_ROWS);
        assert_eq!(log.entries[0].text, "Запись 9999");
        for _ in 0..140 {
            log.push("Ю\n".repeat(30000), true);
        }
        assert!(log.bytes <= MAX_BYTES);
        assert_eq!(log.entries.len(), log.errors);
        assert!(log.entries[0].text.ends_with('…'));
        assert!(!log.entries[0].summary.contains('\n'));
    }
    #[test]
    fn support_report() {
        let mut log = Journal::default();
        log.push("Начало".to_owned(), false);
        log.push("Сбой".to_owned(), true);
        log.only_errors = true;
        let mut s = Settings::default();
        s.extra.insert("private".into(), "hidden".into());
        let report = log.report(&s, "2.0.0", true);
        assert!(
            report.contains("general.bat")
                && report.contains("[Ошибка]")
                && !report.contains("hidden")
        );
        assert!(report.find("Начало") < report.find("Сбой"));
        assert_eq!(
            masked(r"C:\Users\Me\data, c:/users/ME/test", r"C:\Users\Me"),
            r"%USERPROFILE%\data, %USERPROFILE%/test"
        );
    }
}
