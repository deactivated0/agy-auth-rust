use crate::{
    app::{activate, import_one, GcpFlags, Target},
    model::{Account, Credential, Registry},
    oauth, quota,
    store::Store,
};
use anyhow::{bail, Result};
use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    style::{Color, Print, ResetColor, SetBackgroundColor, SetForegroundColor},
    terminal::{self, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::Path,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    List,
    Switch,
    Remove,
}

// Vibrant Cyber/Neon color palette
pub const C_BANNER_1: Color = Color::Rgb {
    r: 244,
    g: 63,
    b: 142,
}; // Rose / Magenta
pub const C_BANNER_2: Color = Color::Rgb {
    r: 168,
    g: 85,
    b: 247,
}; // Electric Purple
pub const C_BANNER_3: Color = Color::Rgb {
    r: 99,
    g: 102,
    b: 241,
}; // Indigo
pub const C_BANNER_4: Color = Color::Rgb {
    r: 59,
    g: 130,
    b: 246,
}; // Sky Blue
pub const C_BANNER_5: Color = Color::Rgb {
    r: 6,
    g: 182,
    b: 212,
}; // Bright Cyan
pub const C_BANNER_6: Color = Color::Rgb {
    r: 16,
    g: 185,
    b: 129,
}; // Emerald Green

pub const C_BORDER: Color = Color::Rgb {
    r: 0,
    g: 220,
    b: 255,
}; // Vibrant Neon Cyan
pub const C_BORDER_DIM: Color = Color::Rgb {
    r: 20,
    g: 110,
    b: 170,
}; // Muted Cyan Divider
pub const C_TITLE: Color = Color::Rgb {
    r: 251,
    g: 191,
    b: 36,
}; // Glowing Amber / Gold

pub const C_ACC_COUNT: Color = Color::Rgb {
    r: 56,
    g: 189,
    b: 248,
}; // Neon Cyan
pub const C_ACT_COUNT: Color = Color::Rgb {
    r: 52,
    g: 211,
    b: 153,
}; // Neon Emerald
pub const C_INA_COUNT: Color = Color::Rgb {
    r: 251,
    g: 113,
    b: 133,
}; // Coral Pink

pub const C_ACTIVE_DOT: Color = Color::Rgb {
    r: 74,
    g: 222,
    b: 128,
}; // Glowing Spring Green
pub const C_IDLE_DOT: Color = Color::Rgb {
    r: 148,
    g: 163,
    b: 184,
}; // Slate Gray

pub const C_SEL_BG: Color = Color::Rgb {
    r: 35,
    g: 45,
    b: 75,
}; // Midnight Cyber Navy
pub const C_SEL_ID: Color = Color::Rgb {
    r: 253,
    g: 224,
    b: 71,
}; // Bright Gold
pub const C_TEXT: Color = Color::Rgb {
    r: 241,
    g: 245,
    b: 249,
}; // Crisp White
pub const C_MUTED: Color = Color::Rgb {
    r: 148,
    g: 163,
    b: 184,
}; // Slate Muted
pub const C_DARK: Color = Color::Rgb {
    r: 71,
    g: 85,
    b: 105,
}; // Divider Slate

pub const C_PROF_DEF: Color = Color::Rgb {
    r: 56,
    g: 189,
    b: 248,
}; // Cyan DEFAULT
pub const C_PROF_ISO: Color = Color::Rgb {
    r: 192,
    g: 132,
    b: 252,
}; // Lavender ISOLATED

pub const C_KEY: Color = Color::Rgb {
    r: 250,
    g: 204,
    b: 21,
}; // Amber/Gold Keys
pub const C_PROMPT: Color = Color::Rgb {
    r: 74,
    g: 222,
    b: 128,
}; // Emerald Prompt

// Aliases for legacy compatibility
pub const C_CYAN: Color = C_BORDER;
pub const C_GREEN: Color = C_ACT_COUNT;

struct TerminalGuard;
impl TerminalGuard {
    fn enter() -> Result<Self> {
        terminal::enable_raw_mode()?;
        execute!(io::stdout(), EnterAlternateScreen, cursor::Hide)?;
        Ok(Self)
    }
}
impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), ResetColor, cursor::Show, LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

pub fn interact(accounts: &[Account], active: &str, mode: Mode) -> Result<Vec<usize>> {
    if accounts.is_empty() {
        bail!("no stored accounts");
    }
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        bail!("interactive terminal required; pass an account query");
    }
    let _guard = TerminalGuard::enter()?;
    let mut selected = accounts.iter().position(|a| a.id == active).unwrap_or(0);
    let mut marked = HashSet::<usize>::new();
    let mut offset = 0usize;
    loop {
        let (_, height) = terminal::size()?;
        let visible = (height as usize).saturating_sub(6).max(1);
        if selected < offset {
            offset = selected;
        }
        if selected >= offset + visible {
            offset = selected + 1 - visible;
        }
        paint_legacy(accounts, active, mode, selected, &marked, offset, visible)?;
        if !event::poll(Duration::from_millis(200))? {
            continue;
        }
        let ev = event::read()?;
        let Event::Key(key) = ev else { continue };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Ok(vec![]),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return Ok(vec![])
            }
            KeyCode::Up | KeyCode::Char('k') => {
                selected = selected.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                selected = (selected + 1).min(accounts.len() - 1);
            }
            KeyCode::Home => selected = 0,
            KeyCode::End => selected = accounts.len() - 1,
            KeyCode::PageUp => selected = selected.saturating_sub(visible),
            KeyCode::PageDown => selected = (selected + visible).min(accounts.len() - 1),
            KeyCode::Char(' ') if mode == Mode::Remove => {
                if !marked.insert(selected) {
                    marked.remove(&selected);
                }
            }
            KeyCode::Enter => {
                return Ok(match mode {
                    Mode::List => vec![],
                    Mode::Switch => vec![selected],
                    Mode::Remove => {
                        if marked.is_empty() {
                            vec![selected]
                        } else {
                            let mut v: Vec<_> = marked.into_iter().collect();
                            v.sort_unstable();
                            v
                        }
                    }
                })
            }
            KeyCode::Char(x) if x.is_ascii_digit() => {
                if let Some(n) = x.to_digit(10) {
                    if n > 0 && (n as usize) <= accounts.len() {
                        selected = n as usize - 1;
                    }
                }
            }
            _ => (),
        }
    }
}

fn paint_legacy(
    accounts: &[Account],
    active: &str,
    mode: Mode,
    selected: usize,
    marked: &HashSet<usize>,
    offset: usize,
    visible: usize,
) -> Result<()> {
    let mut out = io::stdout();
    let (width, _) = terminal::size()?;
    let w = (width as usize).max(12);
    execute!(
        out,
        cursor::MoveTo(0, 0),
        terminal::Clear(ClearType::All),
        SetForegroundColor(C_CYAN),
        Print(" agy-auth-rust "),
        ResetColor
    )?;
    let title = match mode {
        Mode::List => "Accounts",
        Mode::Switch => "Select account",
        Mode::Remove => "Select accounts to remove",
    };
    execute!(
        out,
        Print(format!("| {title} | {} stored\r\n\r\n", accounts.len()))
    )?;
    for (i, a) in accounts.iter().enumerate().skip(offset).take(visible) {
        let indicator = if i == selected { '>' } else { ' ' };
        let active_sign = if a.id == active { '*' } else { ' ' };
        let selected_sign = if marked.contains(&i) { 'x' } else { ' ' };
        let prefix = if mode == Mode::Remove {
            format!("{indicator} [{selected_sign}] {:02} {active_sign} ", i + 1)
        } else {
            format!("{indicator} {:02} {active_sign} ", i + 1)
        };
        let label = a.display();
        let text = format!("{prefix}{label}");
        let value: String = text.chars().take(w.saturating_sub(1)).collect();
        if i == selected {
            execute!(out, SetForegroundColor(C_GREEN))?;
        }
        execute!(out, Print(value), ResetColor, Print("\r\n"))?;
    }
    execute!(out, Print("\r\n"))?;
    let help = match mode {
        Mode::List => "↑↓ Move  |  q/Esc Close",
        Mode::Switch => "↑↓ Move  |  Enter Switch  |  q/Esc Cancel",
        Mode::Remove => "↑↓ Move  |  Space Mark  |  Enter Remove  |  q/Esc Cancel",
    };
    execute!(out, SetForegroundColor(C_MUTED), Print(help), ResetColor)?;
    out.flush()?;
    Ok(())
}

#[derive(Clone)]
pub struct Span {
    pub text: String,
    pub fg: Color,
    pub bg: Color,
}
pub type Line = Vec<Span>;

pub fn span(text: impl Into<String>, fg: Color) -> Span {
    Span {
        text: text.into(),
        fg,
        bg: Color::Reset,
    }
}

pub fn span_bg(text: impl Into<String>, fg: Color, bg: Color) -> Span {
    Span {
        text: text.into(),
        fg,
        bg,
    }
}

pub fn trunc_str(s: &str, max_len: usize) -> String {
    let count = s.chars().count();
    if count <= max_len {
        s.to_string()
    } else if max_len <= 2 {
        s.chars().take(max_len).collect()
    } else {
        let prefix: String = s.chars().take(max_len - 2).collect();
        format!("{prefix}..")
    }
}

pub fn box_row(spans: Vec<Span>, inner: usize, border_col: Color) -> Line {
    let mut total_chars = 0;
    for s in &spans {
        total_chars += s.text.chars().count();
    }
    let mut l = Vec::with_capacity(spans.len() + 3);
    l.push(span("│", border_col));
    l.extend(spans);
    if total_chars < inner {
        l.push(span(" ".repeat(inner - total_chars), Color::Reset));
    }
    l.push(span("│", border_col));
    l
}

pub fn make_gauge(pct: f64, width: usize) -> String {
    let filled = ((pct.clamp(0.0, 100.0) / 100.0) * width as f64).round() as usize;
    let empty = width.saturating_sub(filled);
    format!("[{}{}]", "█".repeat(filled), "░".repeat(empty))
}

pub fn format_relative_countdown(iso: &str) -> String {
    let dt = chrono::DateTime::parse_from_rfc3339(iso)
        .or_else(|_| chrono::DateTime::parse_from_str(iso, "%Y-%m-%dT%H:%M:%SZ"))
        .map(|d| d.with_timezone(&chrono::Utc));

    if let Ok(target) = dt {
        let now = chrono::Utc::now();
        let diff = target - now;
        let total_secs = diff.num_seconds();
        if total_secs <= 0 {
            return "Refreshes soon".to_string();
        }
        let total_mins = total_secs / 60;
        let hours = total_mins / 60;
        let mins = total_mins % 60;
        if hours > 0 {
            format!("Refreshes in {}h {}m", hours, mins)
        } else {
            format!("Refreshes in {}m", mins)
        }
    } else {
        format!("Resets {}", iso)
    }
}

pub fn format_reset_time(iso: &str) -> String {
    format_relative_countdown(iso)
}

pub enum InputState {
    Normal,
    ConfirmDelete(String, String),
    PromptImport,
    PromptAdd,
    PromptCode,
}

fn apply_usage(reg: &mut Registry, usage: &[(String, Result<quota::Usage, String>)]) -> bool {
    let mut updated = false;
    for a in &mut reg.accounts {
        if let Some((_, Ok(u))) = usage.iter().find(|(uid, _)| uid == &a.id) {
            if !u.plan.is_empty() {
                a.plan = Some(u.plan.clone());
            }
            a.quota_5h = u.five_hour.as_ref().map(|b| b.remaining_percent);
            a.quota_weekly = u.weekly.as_ref().map(|b| b.remaining_percent);
            a.quota_reset_5h = u.five_hour.as_ref().and_then(|b| b.reset_time.clone());
            a.quota_reset_weekly = u.weekly.as_ref().and_then(|b| b.reset_time.clone());
            a.quota_group_desc = u.gemini_group().map(|g| g.description.clone());
            updated = true;
        }
    }
    updated
}

const PROMPT_TIMEOUT: Duration = Duration::from_secs(90);

/// Send `hi` through the official `agy` CLI using the live login that was just
/// written for the account. Runs headless with output discarded so it cannot
/// disturb the dashboard, and is killed if it stalls waiting for input.
fn run_live_agy_prompt() -> Result<(), String> {
    let mut child = std::process::Command::new("agy")
        .args(["--print", "hi"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("failed to run agy: {e}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) if started.elapsed() < PROMPT_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "agy prompt timed out after {}s",
                    PROMPT_TIMEOUT.as_secs()
                ));
            }
            Err(e) => return Err(format!("waiting for agy: {e}")),
        }
    }
}

/// Trigger the weekly limit one account at a time. Each account is logged in,
/// sent `hi` through the official `agy` CLI, then its quota is fetched; the
/// previous live login is restored at the end. Sequential on purpose: running
/// several agy sessions at once can make it fall back to the browser sign-in
/// flow. Runs off the UI thread.
fn trigger_weekly_all_async(
    store_paths: crate::paths::Paths,
    accounts: Vec<Account>,
    active_id: String,
    progress: std::sync::mpsc::Sender<String>,
    done: std::sync::mpsc::Sender<Vec<(String, Result<quota::Usage, String>)>>,
) {
    std::thread::spawn(move || {
        let store = Store::new(store_paths);
        let original = if active_id.is_empty() {
            None
        } else {
            store.read_snapshot(&active_id).ok()
        };
        let total = accounts.len();
        let mut results = Vec::with_capacity(total);
        for (index, account) in accounts.iter().enumerate() {
            let _ = progress.send(format!(
                "[{}/{}] Logging in to {} and sending hi...",
                index + 1,
                total,
                account.email
            ));
            let outcome = match store.read_snapshot(&account.id) {
                Ok(cred) => match store.write_live(&cred) {
                    Ok(_) => {
                        let prompt_err = run_live_agy_prompt().err();
                        match quota::fetch(&cred) {
                            Ok(usage) => Ok(usage),
                            Err(e) => Err(match prompt_err {
                                Some(p) => format!("{p}; quota: {e:#}"),
                                None => format!("{e:#}"),
                            }),
                        }
                    }
                    Err(e) => Err(format!("write live token: {e:#}")),
                },
                Err(e) => Err(format!("read snapshot: {e:#}")),
            };
            results.push((account.id.clone(), outcome));
            let _ = progress.send(format!(
                "[{}/{}] {} checked.",
                index + 1,
                total,
                account.email
            ));
        }
        if let Some(cred) = original {
            let _ = store.write_live(&cred);
        }
        let _ = done.send(results);
    });
}

/// Send a prompt through the official `agy` CLI so the Antigravity turn is
/// recorded against the active account (which is what makes the weekly limit
/// bucket appear in the quota API). Runs off the UI thread.
fn send_prompt_async(prompt: String, tx: std::sync::mpsc::Sender<Result<(), String>>) {
    std::thread::spawn(move || {
        let result = std::process::Command::new("agy")
            .args(["--print", prompt.as_str()])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("failed to run agy: {e}"))
            .and_then(|out| {
                if out.status.success() {
                    Ok(())
                } else {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    let detail = stderr
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("agy exited with an error")
                        .trim()
                        .to_string();
                    Err(detail)
                }
            });
        let _ = tx.send(result);
    });
}

pub fn dashboard(
    store: &Store,
    reg: &mut Registry,
    target: Target,
    close_desktop: bool,
    relaunch: bool,
) -> Result<Option<String>> {
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        bail!("interactive terminal required for switcher dashboard");
    }
    let _guard = TerminalGuard::enter()?;
    let mut selected = reg
        .accounts
        .iter()
        .position(|a| a.id == reg.active)
        .unwrap_or(0);
    let mut offset = 0usize;
    let mut input_buf = String::new();
    let mut status_msg =
        "x: trigger weekly limit for all accounts  ·  or type a prompt + Enter".to_string();
    let mut state = InputState::Normal;
    let mut batch_running = false;
    let mut batch_started: Option<Instant> = None;
    let (prompt_tx, prompt_rx) = std::sync::mpsc::channel::<Result<(), String>>();
    let (progress_tx, progress_rx) = std::sync::mpsc::channel::<String>();
    let (batch_tx, batch_rx) =
        std::sync::mpsc::channel::<Vec<(String, Result<quota::Usage, String>)>>();
    let (login_tx, login_rx) = std::sync::mpsc::channel::<Result<Credential, String>>();
    let mut pending_login: Option<oauth::LoginPending> = None;
    let (refresh_tx, refresh_rx) =
        std::sync::mpsc::channel::<Vec<(String, Result<quota::Usage, String>)>>();
    let mut refresh_running = false;
    let mut refresh_started: Option<Instant> = None;

    let (bg_tx, bg_rx) = std::sync::mpsc::channel();
    {
        let accounts = reg.accounts.clone();
        let store_paths = store.paths.clone();
        std::thread::spawn(move || {
            let bg_store = Store::new(store_paths);
            let usage = quota::fetch_all(&bg_store, &accounts);
            let _ = bg_tx.send(usage);
        });
    }

    loop {
        if let Ok(usage) = bg_rx.try_recv() {
            let cur_id = reg.accounts.get(selected).map(|a| a.id.clone());
            if apply_usage(reg, &usage) {
                let _ = reg.normalize();
                let _ = store.save(reg);
                if let Some(ref cid) = cur_id {
                    if let Some(pos) = reg.accounts.iter().position(|a| &a.id == cid) {
                        selected = pos;
                    }
                }
            }
        }
        if let Ok(msg) = progress_rx.try_recv() {
            status_msg = msg;
        }
        if let Ok(results) = batch_rx.try_recv() {
            batch_running = false;
            let elapsed = batch_started
                .take()
                .map(|t| t.elapsed().as_secs_f32())
                .unwrap_or_default();
            apply_usage(reg, &results);
            let _ = reg.normalize();
            let _ = store.save(reg);
            let reported = results
                .iter()
                .filter(|(_, r)| matches!(r, Ok(u) if u.weekly.is_some()))
                .count();
            let failed = results.iter().filter(|(_, r)| r.is_err()).count();
            let total = results.len();
            status_msg = if failed > 0 {
                format!(
                    "Weekly limit: {reported}/{total} accounts reported ({failed} failed) in {elapsed:.1}s."
                )
            } else {
                format!(
                    "Weekly limit triggered for all {total} accounts ({reported} reported) in {elapsed:.1}s."
                )
            };
        }
        if let Ok(results) = refresh_rx.try_recv() {
            refresh_running = false;
            let elapsed = refresh_started
                .take()
                .map(|t| t.elapsed().as_secs_f32())
                .unwrap_or_default();
            let cur_id = reg.accounts.get(selected).map(|a| a.id.clone());
            apply_usage(reg, &results);
            let _ = reg.normalize();
            let _ = store.save(reg);
            if let Some(cid) = cur_id {
                if let Some(pos) = reg.accounts.iter().position(|a| a.id == cid) {
                    selected = pos;
                }
            }
            let total = results.len();
            let failed = results.iter().filter(|(_, r)| r.is_err()).count();
            status_msg = if failed > 0 {
                format!(
                    "Quotas refreshed for {}/{total} accounts ({failed} failed) in {elapsed:.1}s.",
                    total - failed
                )
            } else {
                format!("Quotas refreshed for all {total} accounts in {elapsed:.1}s.")
            };
        }
        if refresh_running && !batch_running {
            if let Some(started) = refresh_started {
                status_msg = format!(
                    "Refreshing quotas... {:.1}s elapsed",
                    started.elapsed().as_secs_f32()
                );
            }
        }
        if let Ok(result) = prompt_rx.try_recv() {
            match result {
                Ok(()) => {
                    let usage = quota::fetch_all(store, &reg.accounts);
                    apply_usage(reg, &usage);
                    let _ = reg.normalize();
                    let _ = store.save(reg);
                    selected = selected.min(reg.accounts.len().saturating_sub(1));
                    status_msg = match reg.accounts.get(selected) {
                        Some(a) => match a.quota_weekly {
                            Some(p) => {
                                format!("{} weekly limit: {p:.2}% remaining.", a.email)
                            }
                            None => format!(
                                "Prompt sent, but {} still reports no weekly bucket.",
                                a.email
                            ),
                        },
                        None => "Prompt sent.".to_string(),
                    };
                }
                Err(e) => status_msg = format!("Antigravity prompt failed: {e}"),
            }
        }
        if let Ok(result) = login_rx.try_recv() {
            match result {
                Ok(cred) => {
                    let email = cred.email.clone();
                    match store.upsert(reg, &cred, "") {
                        Ok((account, inserted)) => {
                            let _ = reg.normalize();
                            let _ = store.save(reg);
                            if let Some(pos) = reg.accounts.iter().position(|a| a.id == account.id)
                            {
                                selected = pos;
                            }
                            status_msg = if inserted {
                                format!("Signed in and added {email}.")
                            } else {
                                format!("Signed in; {email} was already in the list.")
                            };
                        }
                        Err(e) => {
                            status_msg = format!("Signed in as {email}, but saving failed: {e:#}")
                        }
                    }
                }
                Err(e) => status_msg = format!("OAuth login failed: {e}"),
            }
        }
        if reg.accounts.is_empty() {
            bail!("no registered accounts in registry");
        }
        if selected >= reg.accounts.len() {
            selected = reg.accounts.len() - 1;
        }

        let (term_w, term_h) = terminal::size()?;
        let width = term_w as usize;
        let height = (term_h as usize).max(10);

        let horizontal = width >= 100;

        let w_total = if horizontal { 122 } else { 73 };
        let pad_len = width.saturating_sub(w_total) / 2;
        let pad = " ".repeat(pad_len);

        let vault_visible = if horizontal {
            10.max(height.saturating_sub(10)).min(reg.accounts.len())
        } else if height < 34 {
            3.min(reg.accounts.len())
        } else if height >= 46 {
            (height.saturating_sub(38))
                .clamp(4, 10)
                .min(reg.accounts.len())
        } else {
            4.min(reg.accounts.len())
        };

        if selected < offset {
            offset = selected;
        }
        if selected >= offset + vault_visible {
            offset = selected + 1 - vault_visible;
        }

        let lines = if horizontal {
            build_horizontal_lines(
                reg,
                selected,
                offset,
                vault_visible,
                &input_buf,
                &status_msg,
                &state,
                &pad,
                height,
            )
        } else {
            build_compact_lines(
                reg,
                selected,
                offset,
                vault_visible,
                &input_buf,
                &status_msg,
                &state,
                &pad,
            )
        };

        render_frame(&lines, height, width)?;

        if !event::poll(Duration::from_millis(200))? {
            continue;
        }
        let ev = event::read()?;
        let Event::Key(key) = ev else { continue };
        if key.kind == KeyEventKind::Release {
            continue;
        }

        match &state {
            InputState::ConfirmDelete(id_to_del, email_to_del) => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => {
                    let id = id_to_del.clone();
                    let email = email_to_del.clone();
                    let _ = fs::remove_file(store.paths.snapshot(&id));
                    let _ = fs::remove_file(store.paths.install_snapshot(&id));
                    reg.accounts.retain(|a| a.id != id);
                    if reg.active == id {
                        reg.active.clear();
                    }
                    let _ = reg.normalize();
                    let _ = store.save(reg);
                    selected = selected.min(reg.accounts.len().saturating_sub(1));
                    status_msg = format!("Account {email} deleted.");
                    state = InputState::Normal;
                    input_buf.clear();
                }
                _ => {
                    status_msg = "Delete canceled.".to_string();
                    state = InputState::Normal;
                    input_buf.clear();
                }
            },
            InputState::PromptAdd => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => {
                    match store.read_live() {
                        Ok(cred) => match store.upsert(reg, &cred, "") {
                            Ok((account, inserted)) => {
                                let _ = reg.normalize();
                                let _ = store.save(reg);
                                if let Some(pos) =
                                    reg.accounts.iter().position(|a| a.id == account.id)
                                {
                                    selected = pos;
                                }
                                status_msg = if inserted {
                                    format!("Added current CLI session for {}.", account.email)
                                } else {
                                    format!("{} is already in the list.", account.email)
                                };
                            }
                            Err(e) => {
                                status_msg = format!("Failed to add current CLI session: {e:#}");
                            }
                        },
                        Err(e) => {
                            status_msg = format!("Failed to read live CLI credential: {e}");
                        }
                    }
                    state = InputState::Normal;
                    input_buf.clear();
                }
                KeyCode::Char('l') | KeyCode::Char('L') => {
                    // Never read stdin here: the dashboard owns the terminal, so a
                    // blocking prompt would freeze the UI and garble the screen.
                    input_buf.clear();
                    match oauth::login_url(false, "") {
                        Ok((url, pending)) => {
                            pending_login = Some(pending);
                            state = InputState::PromptCode;
                            status_msg = match oauth::open_login_browser(&url) {
                                Ok(()) => {
                                    "Browser opened. Paste callback URL + Enter · Esc cancels"
                                        .to_string()
                                }
                                Err(e) => format!("Open this URL to sign in: {url} ({e})"),
                            };
                        }
                        Err(e) => {
                            status_msg = format!("OAuth login failed: {e}");
                            state = InputState::Normal;
                        }
                    }
                }
                _ => {
                    status_msg = "Add canceled.".to_string();
                    state = InputState::Normal;
                    input_buf.clear();
                }
            },
            InputState::PromptCode => match key.code {
                KeyCode::Esc => {
                    pending_login = None;
                    status_msg = "OAuth login canceled.".to_string();
                    state = InputState::Normal;
                    input_buf.clear();
                }
                KeyCode::Enter => {
                    let raw = input_buf.trim().to_string();
                    input_buf.clear();
                    if raw.is_empty() {
                        status_msg = "Paste the callback URL from the browser first.".to_string();
                    } else if let Some(pending) = pending_login.take() {
                        state = InputState::Normal;
                        status_msg = "Exchanging authorization code...".to_string();
                        let tx = login_tx.clone();
                        std::thread::spawn(move || {
                            let result =
                                oauth::complete_login(pending, &raw).map_err(|e| format!("{e:#}"));
                            let _ = tx.send(result);
                        });
                    }
                }
                KeyCode::Backspace => {
                    input_buf.pop();
                }
                KeyCode::Char(c) => {
                    input_buf.push(c);
                }
                _ => (),
            },
            InputState::PromptImport => match key.code {
                KeyCode::Enter => {
                    let path_str = input_buf.trim().to_string();
                    if path_str.is_empty() {
                        status_msg = "Import canceled (empty path).".to_string();
                    } else {
                        let path = Path::new(&path_str);
                        match import_one(
                            store,
                            reg,
                            path,
                            "",
                            &GcpFlags::default(),
                            &store.paths.key(),
                        ) {
                            Ok(ids) => {
                                let _ = reg.normalize();
                                let _ = store.save(reg);
                                status_msg = format!("Imported {} account(s).", ids.len());
                            }
                            Err(e) => {
                                status_msg = format!("Import failed: {e}");
                            }
                        }
                    }
                    state = InputState::Normal;
                    input_buf.clear();
                }
                KeyCode::Esc => {
                    status_msg = "Import canceled.".to_string();
                    state = InputState::Normal;
                    input_buf.clear();
                }
                KeyCode::Backspace => {
                    input_buf.pop();
                }
                KeyCode::Char(c) => {
                    input_buf.push(c);
                }
                _ => (),
            },
            InputState::Normal => match key.code {
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    return Ok(None)
                }
                KeyCode::Char(c)
                    if !input_buf.is_empty()
                        && !c.is_ascii_digit()
                        && (c.is_ascii_alphanumeric() || c == ' ' || c == '-' || c == '_') =>
                {
                    input_buf.push(c);
                    status_msg = format!("Press Enter to send \"{input_buf}\" to Antigravity.");
                }
                KeyCode::Char('q') | KeyCode::Esc => return Ok(None),
                KeyCode::Up | KeyCode::Char('k') => {
                    selected = selected.saturating_sub(1);
                    input_buf.clear();
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    selected = (selected + 1).min(reg.accounts.len().saturating_sub(1));
                    input_buf.clear();
                }
                KeyCode::Home => {
                    selected = 0;
                    input_buf.clear();
                }
                KeyCode::End => {
                    selected = reg.accounts.len().saturating_sub(1);
                    input_buf.clear();
                }
                KeyCode::Char('a') | KeyCode::Char('A') => {
                    state = InputState::PromptAdd;
                    status_msg = "Add current CLI login? [y/N] (or 'l' for OAuth browser login):"
                        .to_string();
                    input_buf.clear();
                }
                KeyCode::Char('d') | KeyCode::Char('D') => {
                    let acc = &reg.accounts[selected];
                    state = InputState::ConfirmDelete(acc.id.clone(), acc.email.clone());
                    status_msg = format!("Delete account {}? [y/N]:", acc.email);
                    input_buf.clear();
                }
                KeyCode::Char('r') | KeyCode::Char('R') => {
                    // Refresh off the UI thread: a full sweep takes several
                    // seconds, and blocking here made the dashboard look frozen.
                    if refresh_running {
                        status_msg = "Quota refresh already in progress...".to_string();
                    } else if reg.accounts.is_empty() {
                        status_msg = "No accounts to refresh.".to_string();
                    } else {
                        refresh_running = true;
                        refresh_started = Some(Instant::now());
                        status_msg =
                            format!("Refreshing quotas for {} accounts...", reg.accounts.len());
                        let store_paths = store.paths.clone();
                        let accounts = reg.accounts.clone();
                        let tx = refresh_tx.clone();
                        std::thread::spawn(move || {
                            let refresh_store = Store::new(store_paths);
                            let usage = quota::fetch_all(&refresh_store, &accounts);
                            let _ = tx.send(usage);
                        });
                    }
                    input_buf.clear();
                }
                KeyCode::Char('i') | KeyCode::Char('I') => {
                    state = InputState::PromptImport;
                    status_msg = "Enter path to credential or backup JSON:".to_string();
                    input_buf.clear();
                }
                KeyCode::Char('x') | KeyCode::Char('X') => {
                    if batch_running {
                        status_msg =
                            "Already triggering the weekly limit for all accounts...".to_string();
                    } else if reg.accounts.is_empty() {
                        status_msg = "No accounts to trigger.".to_string();
                    } else {
                        batch_running = true;
                        batch_started = Some(Instant::now());
                        status_msg = format!(
                            "Triggering weekly limits one account at a time ({} total)...",
                            reg.accounts.len()
                        );
                        trigger_weekly_all_async(
                            store.paths.clone(),
                            reg.accounts.clone(),
                            reg.active.clone(),
                            progress_tx.clone(),
                            batch_tx.clone(),
                        );
                    }
                    input_buf.clear();
                }
                KeyCode::Char(c) if c.is_ascii_digit() || c.is_ascii_alphabetic() || c == ' ' => {
                    input_buf.push(c);
                    if let Ok(num) = input_buf.parse::<usize>() {
                        if num >= 1 && num <= reg.accounts.len() {
                            selected = num - 1;
                            status_msg = format!(
                                "Selected #{num}. Press Enter to switch, or Backspace to clear."
                            );
                        } else {
                            status_msg =
                                format!("Row #{num} out of range (1-{})", reg.accounts.len());
                        }
                    } else {
                        status_msg =
                            format!("Prompt \"{}\": Enter sends it to Antigravity.", input_buf);
                    }
                }
                KeyCode::Backspace => {
                    input_buf.pop();
                    if input_buf.is_empty() {
                        status_msg =
                            "x: trigger weekly limit for all accounts  ·  or type a prompt + Enter"
                                .to_string();
                    } else if let Ok(num) = input_buf.parse::<usize>() {
                        if num >= 1 && num <= reg.accounts.len() {
                            selected = num - 1;
                        }
                    }
                }
                KeyCode::Enter => {
                    if !input_buf.trim().is_empty() && input_buf.trim().parse::<usize>().is_err() {
                        let prompt = input_buf.trim().to_string();
                        input_buf.clear();
                        status_msg = format!("Sending \"{prompt}\" to Antigravity...");
                        send_prompt_async(prompt, prompt_tx.clone());
                        continue;
                    }
                    if !input_buf.is_empty() {
                        if let Ok(num) = input_buf.parse::<usize>() {
                            if num >= 1 && num <= reg.accounts.len() {
                                selected = num - 1;
                            }
                        }
                    }
                    let target_account = reg.accounts[selected].clone();
                    let target_id = target_account.id.clone();
                    let name = target_account.display();

                    drop(_guard);
                    match activate(store, reg, &target_id, target, close_desktop, relaunch) {
                        Ok(messages) => {
                            #[cfg(target_os = "linux")]
                            {
                                let _ = std::process::Command::new("notify-send")
                                    .args([
                                        "-a",
                                        "Switch AGY Auth",
                                        "-i",
                                        "preferences-desktop-user",
                                        "Antigravity Auth Switched",
                                        &format!(
                                            "Active account: {name}\nRestart running agy sessions."
                                        ),
                                    ])
                                    .spawn();
                            }
                            println!("Switched to {name}. Restart running agy sessions.");
                            for msg in messages {
                                eprintln!("warning: {msg}");
                            }
                            return Ok(Some(target_id));
                        }
                        Err(err) => {
                            #[cfg(target_os = "linux")]
                            {
                                let _ = std::process::Command::new("notify-send")
                                    .args([
                                        "-u",
                                        "critical",
                                        "-a",
                                        "Switch AGY Auth",
                                        "-i",
                                        "dialog-error",
                                        "Antigravity Auth Switch Failed",
                                        &format!("{err:#}"),
                                    ])
                                    .spawn();
                            }
                            eprintln!("error switching to {name}: {err:#}");
                            return Err(err);
                        }
                    }
                }
                _ => (),
            },
        }
    }
}

fn render_frame(lines: &[Line], term_h: usize, _term_w: usize) -> Result<()> {
    let mut out = io::stdout();
    execute!(out, cursor::MoveTo(0, 0))?;
    let render_rows = lines.len().min(term_h);
    for (row_idx, line) in lines.iter().take(render_rows).enumerate() {
        execute!(
            out,
            cursor::MoveTo(0, row_idx as u16),
            terminal::Clear(ClearType::CurrentLine)
        )?;
        for span in line {
            if span.bg != Color::Reset {
                execute!(out, SetBackgroundColor(span.bg))?;
            }
            if span.fg != Color::Reset {
                execute!(out, SetForegroundColor(span.fg))?;
            }
            execute!(out, Print(&span.text), ResetColor)?;
        }
    }
    // Clear leftover lines below rendered frame
    for r in render_rows..term_h {
        execute!(
            out,
            cursor::MoveTo(0, r as u16),
            terminal::Clear(ClearType::CurrentLine)
        )?;
    }
    out.flush()?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn build_horizontal_lines(
    reg: &Registry,
    selected: usize,
    offset: usize,
    vault_visible: usize,
    input_buf: &str,
    status_msg: &str,
    state: &InputState,
    pad: &str,
    height: usize,
) -> Vec<Line> {
    let total_count = reg.accounts.len();
    let active_count = if reg.accounts.iter().any(|a| a.id == reg.active) {
        1
    } else {
        0
    };
    let pro_count = reg
        .accounts
        .iter()
        .filter(|a| {
            matches!(
                a.plan.as_deref(),
                Some("Pro") | Some("Google AI Plus") | Some("Ultra")
            )
        })
        .count();
    let free_count = total_count.saturating_sub(pro_count);

    let mut lines = Vec::with_capacity(30);

    // 1. Top Header Banner (compact wide banner)
    if height >= 28 {
        lines.push(vec![
            span(pad, Color::Reset),
            span(
                "   █████╗  ██████╗ ██╗   ██╗      █████╗ ██╗   ██╗████████╗██╗  ██╗",
                C_BANNER_2,
            ),
            span("    │  ", C_BORDER_DIM),
            span("A G Y  A U T H  /  R U S T", C_TEXT),
            span("   ", Color::Reset),
            span("● ", C_ACT_COUNT),
            span("SYSTEM READY", C_TEXT),
        ]);
        lines.push(vec![
            span(pad, Color::Reset),
            span(
                "  ██╔══██╗██╔════╝ ╚██╗ ██╔╝     ██╔══██╗██║   ██║╚══██╔══╝██║  ██║",
                C_BANNER_4,
            ),
            span("    │  ", C_BORDER_DIM),
            span("MULTI-ACCOUNT CONTROL", C_MUTED),
            span("      ", Color::Reset),
            span(
                format!("ACTIVE: {:02} / {:02}", selected + 1, total_count),
                C_TITLE,
            ),
        ]);
        lines.push(vec![
            span(pad, Color::Reset),
            span(
                "  ╚═╝  ╚═╝ ╚═════╝    ╚═╝        ╚═╝  ╚═╝ ╚═════╝    ╚═╝   ╚═╝  ╚═╝",
                C_BANNER_6,
            ),
            span("    │  ", C_BORDER_DIM),
            span("━".repeat(45), C_BORDER_DIM),
        ]);
    } else {
        lines.push(vec![
            span(pad, Color::Reset),
            span("  ╭─ ", C_BORDER),
            span("AGY AUTH / RUST", C_TITLE),
            span(" ────────────────────────────────────────────────────────────────────────────────────── ", C_BORDER),
            span("● ", C_ACT_COUNT),
            span("SYSTEM READY", C_TEXT),
            span(" ─╮", C_BORDER),
        ]);
    }

    // 2. DASHBOARD OVERVIEW BAR (122 cols outer, 120 inner)
    lines.push(vec![
        span(pad, Color::Reset),
        span("  ╭─ ", C_BORDER),
        span("DASHBOARD OVERVIEW", C_TITLE),
        span(format!(" {}╮", "─".repeat(95)), C_BORDER),
    ]);
    lines.push(vec![
        span(pad, Color::Reset),
        span("  │", C_BORDER),
        span("  ACCOUNTS: ", C_TEXT),
        span(format!("{:02}", total_count), C_ACC_COUNT),
        span("       ACTIVE: ", C_TEXT),
        span(format!("{:02}", active_count), C_ACT_COUNT),
        span(" (●)       PRO / PLUS: ", C_TEXT),
        span(format!("{:02}", pro_count), C_ACT_COUNT),
        span("       FREE: ", C_TEXT),
        span(format!("{:02}", free_count), C_INA_COUNT),
        span("       HEALTH: ", C_TEXT),
        span("100% OPERATIONAL", C_ACT_COUNT),
        span("          │", C_BORDER),
    ]);
    lines.push(vec![
        span(pad, Color::Reset),
        span(format!("  ╰{}╯", "─".repeat(118)), C_BORDER),
    ]);

    // 3. Side-by-Side Main Area (Left: 59 cols, Right: 62 cols)
    let w_left_inner: usize = 57;
    let w_right_inner: usize = 60;

    let mut left_box_lines: Vec<Line> = Vec::with_capacity(20);
    let mut right_box_lines: Vec<Line> = Vec::with_capacity(20);

    // Left Panel: ACCOUNT VAULT (width 59)
    let l_top_title = format!("ACCOUNT VAULT ({} STORED)", total_count);
    let l_dashes = 59usize.saturating_sub(l_top_title.chars().count() + 5);
    left_box_lines.push(vec![
        span("╭─ ", C_BORDER),
        span(&l_top_title, C_TITLE),
        span(format!(" {}╮", "─".repeat(l_dashes)), C_BORDER),
    ]);
    left_box_lines.push(vec![
        span("│", C_BORDER),
        span(
            "  ID STATUS   ACCOUNT / ALIAS          PLAN    5-H   WEEK",
            C_TITLE,
        ),
        span("│", C_BORDER),
    ]);
    left_box_lines.push(vec![
        span("│", C_BORDER),
        span(
            "  ── ───────  ──────────────────────── ─────── ───── ────",
            C_DARK,
        ),
        span("│", C_BORDER),
    ]);

    let num_rows = vault_visible.max(10);
    for i in offset..(offset + num_rows) {
        if i < total_count {
            let acc = &reg.accounts[i];
            let is_active = acc.id == reg.active;
            let is_selected = i == selected;

            let id_str = format!("{:02}", i + 1);
            let (dot, st_txt, st_col) = if is_active {
                ("●", "ACTIVE", C_ACTIVE_DOT)
            } else {
                ("○", "IDLE  ", C_IDLE_DOT)
            };

            let name = if acc.alias.is_empty() {
                acc.email.clone()
            } else {
                format!("{} ({})", acc.alias, acc.email)
            };
            let name_padded = format!("{:<24}", trunc_str(&name, 24));

            let plan_label = match acc.plan.as_deref() {
                Some("Pro") => "Pro    ",
                Some("Google AI Plus") => "AI Plus",
                Some("Ultra") => "Ultra  ",
                _ => "Free   ",
            };
            let plan_col = if plan_label.starts_with("Pro")
                || plan_label.starts_with("AI")
                || plan_label.starts_with("Ultra")
            {
                C_ACT_COUNT
            } else {
                C_MUTED
            };

            let is_pro = matches!(
                acc.plan.as_deref(),
                Some("Pro") | Some("Google AI Plus") | Some("Ultra")
            );
            let h5_str = if is_pro {
                acc.quota_5h
                    .map(|p| {
                        if p >= 99.95 {
                            " 100%".into()
                        } else {
                            format!("{:>4.1}%", p)
                        }
                    })
                    .unwrap_or_else(|| " 100%".into())
            } else {
                "  -- ".into()
            };
            let wk_str = acc
                .quota_weekly
                .map(|p| {
                    if p >= 99.95 {
                        "100%".into()
                    } else {
                        format!("{:>3.0}%", p)
                    }
                })
                .unwrap_or_else(|| "100%".into());

            let row_bg = if is_selected { C_SEL_BG } else { Color::Reset };
            let text_col = C_TEXT;

            left_box_lines.push(vec![
                span("│", C_BORDER),
                span_bg("  ", text_col, row_bg),
                span_bg(
                    id_str,
                    if is_selected { C_SEL_ID } else { C_ACC_COUNT },
                    row_bg,
                ),
                span_bg(" ", text_col, row_bg),
                span_bg(dot, st_col, row_bg),
                span_bg(" ", text_col, row_bg),
                span_bg(st_txt, st_col, row_bg),
                span_bg(" ", text_col, row_bg),
                span_bg(
                    name_padded,
                    if !acc.alias.is_empty() {
                        C_TITLE
                    } else {
                        text_col
                    },
                    row_bg,
                ),
                span_bg(" ", text_col, row_bg),
                span_bg(plan_label, plan_col, row_bg),
                span_bg(" ", text_col, row_bg),
                span_bg(
                    format!("{:>5}", h5_str),
                    if is_pro { C_ACT_COUNT } else { C_DARK },
                    row_bg,
                ),
                span_bg(" ", text_col, row_bg),
                span_bg(format!("{:>4}", wk_str), C_TEXT, row_bg),
                span("│", C_BORDER),
            ]);
        } else {
            left_box_lines.push(vec![
                span("│", C_BORDER),
                span(" ".repeat(w_left_inner), Color::Reset),
                span("│", C_BORDER),
            ]);
        }
    }

    left_box_lines.push(vec![
        span("├", C_BORDER),
        span("─".repeat(w_left_inner), C_BORDER),
        span("┤", C_BORDER),
    ]);
    left_box_lines.push(vec![
        span("│", C_BORDER),
        span("  ● ACTIVE: ", C_ACT_COUNT),
        span(format!("{:02}", active_count), C_TEXT),
        span("   ○ IDLE: ", C_MUTED),
        span(
            format!("{:02}", total_count.saturating_sub(active_count)),
            C_TEXT,
        ),
        span("   PRO: ", C_ACT_COUNT),
        span(format!("{:02}", pro_count), C_TEXT),
        span("   FREE: ", C_INA_COUNT),
        span(format!("{:02}", free_count), C_TEXT),
        span("        │", C_BORDER),
    ]);

    // Right Panel: SELECTED ACCOUNT & LIVE USAGE (width 62, inner 60)
    let cur_acc = &reg.accounts[selected];
    let is_cur_active = cur_acc.id == reg.active;
    let is_cur_pro = matches!(
        cur_acc.plan.as_deref(),
        Some("Pro") | Some("Google AI Plus") | Some("Ultra")
    );

    let r_badge = format!("[ {:02} / {:02} ]", selected + 1, total_count);
    let r_prefix = "╭─ SELECTED ACCOUNT & USAGE ";
    let r_suffix = format!(" {r_badge} ╮");
    let r_dashes = 62usize.saturating_sub(r_prefix.chars().count() + r_suffix.chars().count());
    right_box_lines.push(vec![
        span(r_prefix, C_BORDER),
        span(format!("{} ", "─".repeat(r_dashes)), C_BORDER),
        span(&r_badge, C_KEY),
        span(" ╮", C_BORDER),
    ]);

    // Row 1: Account Display
    let acc_disp = trunc_str(&cur_acc.display(), 46);
    right_box_lines.push(vec![
        span("│", C_BORDER),
        span("  ACCOUNT: ", C_TITLE),
        span(format!("{:<48}", acc_disp), C_TEXT),
        span("│", C_BORDER),
    ]);

    // Row 2: Status & Profile
    let prof_display = if cur_acc.id == reg.active || cur_acc.has_desktop {
        "DEFAULT"
    } else {
        "ISOLATED"
    };
    right_box_lines.push(vec![
        span("│", C_BORDER),
        span("  STATUS:  ", C_TITLE),
        span(
            if is_cur_active {
                "● ACTIVE (Current)"
            } else {
                "○ IDLE            "
            },
            if is_cur_active {
                C_ACTIVE_DOT
            } else {
                C_IDLE_DOT
            },
        ),
        span("     PROFILE: ", C_TITLE),
        span(
            format!("{:<13}", prof_display),
            if cur_acc.id == reg.active || cur_acc.has_desktop {
                C_PROF_DEF
            } else {
                C_PROF_ISO
            },
        ),
        span("│", C_BORDER),
    ]);

    // Row 3: Added & Tier
    let plan_text = match cur_acc.plan.as_deref() {
        Some(p) if !p.is_empty() => p,
        _ => "Free Tier",
    };
    right_box_lines.push(vec![
        span("│", C_BORDER),
        span("  ADDED:   ", C_TITLE),
        span(cur_acc.added_at.format("%Y-%m-%d").to_string(), C_TEXT),
        span("          TIER:    ", C_TITLE),
        span(
            format!("{:<20}", plan_text),
            if is_cur_pro { C_ACT_COUNT } else { C_MUTED },
        ),
        span("│", C_BORDER),
    ]);

    // Row 4: Section Divider
    let section_title = if is_cur_pro {
        "── GEMINI MODELS (PRO) "
    } else {
        "── GEMINI MODELS (FREE) "
    };
    let sec_dashes = w_right_inner.saturating_sub(section_title.chars().count() + 2);
    right_box_lines.push(vec![
        span("│", C_BORDER),
        span("  ", C_BORDER),
        span(section_title, C_TITLE),
        span(format!("{}│", "─".repeat(sec_dashes)), C_BORDER),
    ]);

    // Row 5: Models description
    let models_desc = cur_acc
        .quota_group_desc
        .as_deref()
        .unwrap_or(if is_cur_pro {
            "Models within this group: Gemini Flash, Gemini Pro"
        } else {
            "Models within this group: Gemini Flash"
        });
    right_box_lines.push(box_row(
        vec![
            span("  ", C_TEXT),
            span(trunc_str(models_desc, 56), C_MUTED),
        ],
        w_right_inner,
        C_BORDER,
    ));

    // Rows 6, 7, 8: Weekly Usage
    let q_5h = cur_acc.quota_5h.unwrap_or(100.0);
    let q_wk = cur_acc.quota_weekly.unwrap_or(100.0);
    let reset_5h_str = cur_acc
        .quota_reset_5h
        .as_deref()
        .map(format_relative_countdown)
        .unwrap_or_else(|| "Refreshes in 5h 00m".into());
    let reset_wk_str = cur_acc
        .quota_reset_weekly
        .as_deref()
        .map(format_relative_countdown)
        .unwrap_or_else(|| "Refreshes in 165h 00m".into());

    let gauge_bar_len = 44;

    right_box_lines.push(box_row(
        vec![span("  Weekly Limit Remaining", C_TEXT)],
        w_right_inner,
        C_BORDER,
    ));

    let gauge_wk = make_gauge(q_wk, gauge_bar_len);
    let wk_pct_col = if q_wk >= 50.0 {
        C_ACT_COUNT
    } else if q_wk >= 20.0 {
        C_KEY
    } else {
        C_INA_COUNT
    };
    right_box_lines.push(box_row(
        vec![
            span("    ", Color::Reset),
            span(gauge_wk, wk_pct_col),
            span(format!(" {:>6.2}%", q_wk), wk_pct_col),
        ],
        w_right_inner,
        C_BORDER,
    ));

    right_box_lines.push(box_row(
        vec![span(format!("    {}", reset_wk_str), C_MUTED)],
        w_right_inner,
        C_BORDER,
    ));

    // Rows 9, 10, 11: Five Hour Usage
    right_box_lines.push(box_row(
        vec![span(
            "  Five Hour Limit Remaining",
            if is_cur_pro { C_TEXT } else { C_MUTED },
        )],
        w_right_inner,
        C_BORDER,
    ));

    if is_cur_pro {
        let gauge_5h = make_gauge(q_5h, gauge_bar_len);
        let h5_pct_col = if q_5h >= 50.0 {
            C_ACT_COUNT
        } else if q_5h >= 20.0 {
            C_KEY
        } else {
            C_INA_COUNT
        };
        right_box_lines.push(box_row(
            vec![
                span("    ", Color::Reset),
                span(gauge_5h, h5_pct_col),
                span(format!(" {:>6.2}%", q_5h), h5_pct_col),
            ],
            w_right_inner,
            C_BORDER,
        ));

        right_box_lines.push(box_row(
            vec![span(format!("    {}", reset_5h_str), C_MUTED)],
            w_right_inner,
            C_BORDER,
        ));
    } else {
        right_box_lines.push(box_row(
            vec![span(
                "    N/A  (Standard Free tier has weekly quota only)",
                C_DARK,
            )],
            w_right_inner,
            C_BORDER,
        ));

        right_box_lines.push(box_row(
            vec![span("    Refreshes on weekly cycle", C_MUTED)],
            w_right_inner,
            C_BORDER,
        ));
    }

    // Row 12: Command Center Divider
    right_box_lines.push(vec![
        span("├", C_BORDER),
        span("─".repeat(w_right_inner), C_BORDER),
        span("┤", C_BORDER),
    ]);

    // Rows 13, 14, 15: Commands
    right_box_lines.push(box_row(
        vec![
            span("  ", C_TEXT),
            span(format!("[1-{}]", total_count), C_KEY),
            span(" Switch Account       ", C_TEXT),
            span("[A]", C_KEY),
            span(" Add Session", C_TEXT),
        ],
        w_right_inner,
        C_BORDER,
    ));
    right_box_lines.push(box_row(
        vec![
            span("  ", C_TEXT),
            span("[D]", C_KEY),
            span("  Delete Account   ", C_TEXT),
            span("[X]", C_KEY),
            span(" Trigger All Weekly   ", C_TEXT),
            span("[I]", C_KEY),
            span(" Import", C_TEXT),
        ],
        w_right_inner,
        C_BORDER,
    ));
    right_box_lines.push(box_row(
        vec![
            span("  ", C_TEXT),
            span("[R]", C_KEY),
            span("    Refresh Quotas       ", C_TEXT),
            span("[Q]", C_KEY),
            span(" Quit Switcher", C_TEXT),
        ],
        w_right_inner,
        C_BORDER,
    ));

    // Row 16: Prompt line
    let prompt_display = match state {
        InputState::Normal => {
            if input_buf.is_empty() {
                "_".to_string()
            } else {
                format!("{input_buf}_")
            }
        }
        InputState::PromptImport | InputState::PromptCode => format!("{input_buf}_"),
        InputState::ConfirmDelete(_, _) | InputState::PromptAdd => "_".to_string(),
    };
    right_box_lines.push(box_row(
        vec![
            span("  ❯ ", C_PROMPT),
            span(trunc_str(&prompt_display, 54), C_TEXT),
        ],
        w_right_inner,
        C_BORDER,
    ));

    // Row 17: Status message
    right_box_lines.push(box_row(
        vec![span("  ", C_TEXT), span(trunc_str(status_msg, 56), C_TITLE)],
        w_right_inner,
        C_BORDER,
    ));

    // Equalize left and right boxes so bottom borders align
    while right_box_lines.len() < left_box_lines.len() {
        right_box_lines.push(box_row(
            vec![span(" ", Color::Reset)],
            w_right_inner,
            C_BORDER,
        ));
    }
    while left_box_lines.len() < right_box_lines.len() {
        left_box_lines.push(box_row(
            vec![span(" ", Color::Reset)],
            w_left_inner,
            C_BORDER,
        ));
    }

    left_box_lines.push(vec![
        span("╰", C_BORDER),
        span("─".repeat(w_left_inner), C_BORDER),
        span("╯", C_BORDER),
    ]);
    right_box_lines.push(vec![
        span("╰", C_BORDER),
        span("─".repeat(w_right_inner), C_BORDER),
        span("╯", C_BORDER),
    ]);

    // Combine Left and Right box lines side-by-side
    let max_side_rows = left_box_lines.len().max(right_box_lines.len());
    for r in 0..max_side_rows {
        let mut row_spans = vec![span(pad, Color::Reset)];
        if r < left_box_lines.len() {
            row_spans.extend(left_box_lines[r].clone());
        } else {
            row_spans.push(span(" ".repeat(59), Color::Reset));
        }
        row_spans.push(span(" ", Color::Reset)); // 1 space gap
        if r < right_box_lines.len() {
            row_spans.extend(right_box_lines[r].clone());
        } else {
            row_spans.push(span(" ".repeat(62), Color::Reset));
        }
        lines.push(row_spans);
    }

    lines
}

#[allow(clippy::too_many_arguments)]
fn build_compact_lines(
    reg: &Registry,
    selected: usize,
    offset: usize,
    vault_visible: usize,
    input_buf: &str,
    status_msg: &str,
    state: &InputState,
    pad: &str,
) -> Vec<Line> {
    let b_border = C_BORDER;
    let total_count = reg.accounts.len();
    let active_count = if reg.accounts.iter().any(|a| a.id == reg.active) {
        1
    } else {
        0
    };
    let pro_count = reg
        .accounts
        .iter()
        .filter(|a| {
            matches!(
                a.plan.as_deref(),
                Some("Pro") | Some("Google AI Plus") | Some("Ultra")
            )
        })
        .count();
    let free_count = total_count.saturating_sub(pro_count);

    let mut lines = Vec::with_capacity(25);

    // 1. Compact Header (2 lines)
    lines.push(vec![
        span(pad, Color::Reset),
        span(
            format!(
                "{:^73}",
                "█████╗  ██████╗ ██╗   ██╗      █████╗ ██╗   ██╗████████╗██╗  ██╗"
            ),
            C_BANNER_2,
        ),
    ]);
    lines.push(vec![
        span(pad, Color::Reset),
        span("━".repeat(73), C_BORDER_DIM),
    ]);

    // 2. DASHBOARD Stat Box (5 lines)
    lines.push(vec![
        span(pad, Color::Reset),
        span("╭─ ", b_border),
        span("DASHBOARD", C_TITLE),
        span(format!(" {}╮", "─".repeat(59)), b_border),
    ]);
    lines.push(vec![
        span(pad, Color::Reset),
        span("│", b_border),
        span(format!("{:^23}", "ACCOUNTS"), C_ACC_COUNT),
        span(format!("{:^25}", "ACTIVE"), C_ACT_COUNT),
        span(format!("{:^23}", "INACTIVE"), C_INA_COUNT),
        span("│", b_border),
    ]);
    lines.push(vec![
        span(pad, Color::Reset),
        span("│", b_border),
        span(
            format!("{:^23}", format!("{:02}", total_count)),
            C_ACC_COUNT,
        ),
        span(
            format!("{:^25}", format!("{:02}", active_count)),
            C_ACT_COUNT,
        ),
        span(format!("{:^23}", format!("{:02}", free_count)), C_INA_COUNT),
        span("│", b_border),
    ]);
    lines.push(vec![
        span(pad, Color::Reset),
        span("│", b_border),
        span(format!("{:^23}", "━━━━━━━━━"), C_ACC_COUNT),
        span(format!("{:^25}", "━━━━━━━━━"), C_ACT_COUNT),
        span(format!("{:^23}", "━━━━━━━━━"), C_INA_COUNT),
        span("│", b_border),
    ]);
    lines.push(vec![
        span(pad, Color::Reset),
        span(format!("╰{}╯", "─".repeat(71)), b_border),
    ]);

    // 3. ACCOUNT VAULT Card (Table with 5H and WEEKLY columns)
    lines.push(vec![
        span(pad, Color::Reset),
        span("╭─ ", b_border),
        span("ACCOUNT VAULT", C_TITLE),
        span(format!(" {}╮", "─".repeat(55)), b_border),
    ]);
    lines.push(vec![
        span(pad, Color::Reset),
        span("│", b_border),
        span(
            "  ID STATUS   ACCOUNT / ALIAS          PLAN    5-H   WEEK",
            C_TITLE,
        ),
        span("│", b_border),
    ]);
    lines.push(vec![
        span(pad, Color::Reset),
        span("│", b_border),
        span(
            "  ── ───────  ──────────────────────── ─────── ───── ────",
            C_DARK,
        ),
        span("│", b_border),
    ]);

    for i in offset..(offset + vault_visible).min(total_count) {
        let acc = &reg.accounts[i];
        let is_active = acc.id == reg.active;
        let is_selected = i == selected;

        let id_str = format!("{:02}", i + 1);
        let (dot, st_txt, st_col) = if is_active {
            ("●", "ACTIVE", C_ACTIVE_DOT)
        } else {
            ("○", "IDLE  ", C_IDLE_DOT)
        };

        let name = if acc.alias.is_empty() {
            acc.email.clone()
        } else {
            format!("{} ({})", acc.alias, acc.email)
        };
        let name_padded = format!("{:<24}", trunc_str(&name, 24));

        let plan_label = match acc.plan.as_deref() {
            Some("Pro") => "Pro    ",
            Some("Google AI Plus") => "AI Plus",
            Some("Ultra") => "Ultra  ",
            _ => "Free   ",
        };
        let plan_col = if plan_label.starts_with("Pro") || plan_label.starts_with("AI") {
            C_ACT_COUNT
        } else {
            C_MUTED
        };

        let is_pro = matches!(
            acc.plan.as_deref(),
            Some("Pro") | Some("Google AI Plus") | Some("Ultra")
        );
        let h5_str = if is_pro {
            acc.quota_5h
                .map(|p| {
                    if p >= 99.95 {
                        " 100%".into()
                    } else {
                        format!("{:>4.1}%", p)
                    }
                })
                .unwrap_or_else(|| " 100%".into())
        } else {
            "  -- ".into()
        };
        let wk_str = acc
            .quota_weekly
            .map(|p| {
                if p >= 99.95 {
                    "100%".into()
                } else {
                    format!("{:>3.0}%", p)
                }
            })
            .unwrap_or_else(|| "100%".into());

        let row_bg = if is_selected { C_SEL_BG } else { Color::Reset };
        let text_col = C_TEXT;

        lines.push(vec![
            span(pad, Color::Reset),
            span("│", b_border),
            span_bg("  ", text_col, row_bg),
            span_bg(
                id_str,
                if is_selected { C_SEL_ID } else { C_ACC_COUNT },
                row_bg,
            ),
            span_bg(" ", text_col, row_bg),
            span_bg(dot, st_col, row_bg),
            span_bg(" ", text_col, row_bg),
            span_bg(st_txt, st_col, row_bg),
            span_bg(" ", text_col, row_bg),
            span_bg(
                name_padded,
                if !acc.alias.is_empty() {
                    C_TITLE
                } else {
                    text_col
                },
                row_bg,
            ),
            span_bg(" ", text_col, row_bg),
            span_bg(plan_label, plan_col, row_bg),
            span_bg(" ", text_col, row_bg),
            span_bg(
                format!("{:>5}", h5_str),
                if is_pro { C_ACT_COUNT } else { C_DARK },
                row_bg,
            ),
            span_bg(" ", text_col, row_bg),
            span_bg(format!("{:>4}", wk_str), C_TEXT, row_bg),
            span("│", b_border),
        ]);
    }

    lines.push(vec![
        span(pad, Color::Reset),
        span("│", b_border),
        span("  ● ACTIVE: ", C_ACT_COUNT),
        span(format!("{:02}", active_count), C_TEXT),
        span("   ○ IDLE: ", C_MUTED),
        span(
            format!("{:02}", total_count.saturating_sub(active_count)),
            C_TEXT,
        ),
        span("   PRO: ", C_ACT_COUNT),
        span(format!("{:02}", pro_count), C_TEXT),
        span("   FREE: ", C_INA_COUNT),
        span(format!("{:02}", free_count), C_TEXT),
        span("        │", b_border),
    ]);
    lines.push(vec![
        span(pad, Color::Reset),
        span(format!("╰{}╯", "─".repeat(71)), b_border),
    ]);

    // 4. Compact ACCOUNT DETAILS & USAGE Card
    let cur_acc = &reg.accounts[selected];
    let is_cur_pro = matches!(
        cur_acc.plan.as_deref(),
        Some("Pro") | Some("Google AI Plus") | Some("Ultra")
    );
    let badge = format!("[ {:02} / {:02} ]", selected + 1, total_count);
    let d_prefix = "╭─ ACCOUNT DETAILS & USAGE ";
    let d_suffix = format!(" {badge} ╮");
    let d_dashes = 73usize.saturating_sub(d_prefix.chars().count() + d_suffix.chars().count());
    lines.push(vec![
        span(pad, Color::Reset),
        span(d_prefix, b_border),
        span(format!("{} ", "─".repeat(d_dashes)), b_border),
        span(&badge, C_KEY),
        span(" ╮", b_border),
    ]);

    let email_display = cur_acc.display();
    lines.push(vec![
        span(pad, Color::Reset),
        span("│", b_border),
        span("  EMAIL: ", C_TITLE),
        span(format!("{:<62}", trunc_str(&email_display, 62)), C_TEXT),
        span("│", b_border),
    ]);

    let q_5h = cur_acc.quota_5h.unwrap_or(100.0);
    let q_wk = cur_acc.quota_weekly.unwrap_or(100.0);
    let reset_5h_str = cur_acc
        .quota_reset_5h
        .as_deref()
        .map(format_relative_countdown)
        .unwrap_or_else(|| "Refreshes in 5h 00m".into());
    let reset_wk_str = cur_acc
        .quota_reset_weekly
        .as_deref()
        .map(format_relative_countdown)
        .unwrap_or_else(|| "Refreshes in 165h 00m".into());

    let models_desc = cur_acc
        .quota_group_desc
        .as_deref()
        .unwrap_or(if is_cur_pro {
            "Models within this group: Gemini Flash, Gemini Pro"
        } else {
            "Models within this group: Gemini Flash"
        });

    lines.push(box_row(
        vec![
            span("  GEMINI: ", C_TITLE),
            span(trunc_str(models_desc, 58), C_MUTED),
        ],
        71,
        b_border,
    ));

    if is_cur_pro {
        let gauge_wk = make_gauge(q_wk, 16);
        let gauge_5h = make_gauge(q_5h, 16);
        lines.push(box_row(
            vec![
                span("  WEEKLY: ", C_TITLE),
                span(
                    gauge_wk,
                    if q_wk >= 50.0 {
                        C_ACT_COUNT
                    } else if q_wk >= 20.0 {
                        C_KEY
                    } else {
                        C_INA_COUNT
                    },
                ),
                span(format!(" {:>6.2}%", q_wk), C_TEXT),
                span(format!(" · {}", reset_wk_str), C_MUTED),
            ],
            71,
            b_border,
        ));
        lines.push(box_row(
            vec![
                span("  5-HOUR: ", C_TITLE),
                span(
                    gauge_5h,
                    if q_5h >= 50.0 {
                        C_ACT_COUNT
                    } else if q_5h >= 20.0 {
                        C_KEY
                    } else {
                        C_INA_COUNT
                    },
                ),
                span(format!(" {:>6.2}%", q_5h), C_TEXT),
                span(format!(" · {}", reset_5h_str), C_MUTED),
            ],
            71,
            b_border,
        ));
    } else {
        let gauge_wk = make_gauge(q_wk, 16);
        lines.push(box_row(
            vec![
                span("  WEEKLY: ", C_TITLE),
                span(
                    gauge_wk,
                    if q_wk >= 50.0 {
                        C_ACT_COUNT
                    } else if q_wk >= 20.0 {
                        C_KEY
                    } else {
                        C_INA_COUNT
                    },
                ),
                span(format!(" {:>6.2}%", q_wk), C_TEXT),
                span(format!(" · {}", reset_wk_str), C_MUTED),
            ],
            71,
            b_border,
        ));
        lines.push(box_row(
            vec![
                span("  5-HOUR: ", C_MUTED),
                span("N/A (Free Tier has weekly quota only)", C_DARK),
            ],
            71,
            b_border,
        ));
    }
    lines.push(vec![
        span(pad, Color::Reset),
        span(format!("╰{}╯", "─".repeat(71)), b_border),
    ]);

    // 5. Compact COMMAND & TERMINAL Card (4 lines)
    lines.push(vec![
        span(pad, Color::Reset),
        span("╭─ ", b_border),
        span("COMMAND CENTER & TERMINAL", C_TITLE),
        span(format!(" {}╮", "─".repeat(43)), b_border),
    ]);
    lines.push(vec![
        span(pad, Color::Reset),
        span("│", b_border),
        span("  ", C_TEXT),
        span(format!("[1-{}]", total_count), C_KEY),
        span(" SWITCH ", C_TEXT),
        span("[A]", C_KEY),
        span(" ADD  ", C_TEXT),
        span("[D]", C_KEY),
        span(" DEL  ", C_TEXT),
        span("[X]", C_KEY),
        span(" ALL  ", C_TEXT),
        span("[I]", C_KEY),
        span(" IMP  ", C_TEXT),
        span("[R]", C_KEY),
        span(" REF  ", C_TEXT),
        span("[Q]", C_KEY),
        span(" QUIT", C_TEXT),
        span(" │", b_border),
    ]);

    let prompt_display = match state {
        InputState::Normal => {
            if input_buf.is_empty() {
                "_".to_string()
            } else {
                format!("{input_buf}_")
            }
        }
        InputState::PromptImport | InputState::PromptCode => format!("{input_buf}_"),
        InputState::ConfirmDelete(_, _) | InputState::PromptAdd => "_".to_string(),
    };
    let prompt_val = trunc_str(&prompt_display, 12);
    let status_val = trunc_str(status_msg, 50);
    lines.push(vec![
        span(pad, Color::Reset),
        span("│", b_border),
        span("  ❯ ", C_PROMPT),
        span(format!("{:<12}", prompt_val), C_TEXT),
        span("  ·  ", C_MUTED),
        span(format!("{:<50}", status_val), C_TITLE),
        span("│", b_border),
    ]);
    lines.push(vec![
        span(pad, Color::Reset),
        span(format!("╰{}╯", "─".repeat(71)), b_border),
    ]);

    lines
}
