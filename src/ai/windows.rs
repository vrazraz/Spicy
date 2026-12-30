//! Start a selected CLI without a shell or console. Use the standard user's
//! UAC token even when the disk scanner is elevated. Keep the process tree
//! in a kill-on-close job so navigation, timeouts and closing Spicy cancel it.
use super::{
    provider::{LIMIT, TIMEOUT},
    Agent, Connection, Error, Result, Worker,
};
use std::{
    io::{self, Read, Write},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    time::Instant,
};
use windows::{
    core::{w, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        Security::*,
        Storage::Packaging::Appx::*,
        System::{JobObjects::*, Threading::*},
    },
};

// The Store installation is not normally on Explorer's PATH.
pub(super) fn desktop_codex() -> Option<PathBuf> {
    let family = w!("OpenAI.Codex_2p2nqsd0c76g0");
    let (mut count, mut length) = (0, 0);
    unsafe {
        if GetPackagesByPackageFamily(family, &mut count, None, &mut length, PWSTR::null())
            != ERROR_INSUFFICIENT_BUFFER
        {
            return None;
        }
        let mut names = vec![PWSTR::null(); count as usize];
        let mut buf = vec![0u16; length as usize];
        if GetPackagesByPackageFamily(
            family,
            &mut count,
            Some(names.as_mut_ptr()),
            &mut length,
            PWSTR(buf.as_mut_ptr()),
        ) != ERROR_SUCCESS
        {
            return None;
        }
        for full in names.into_iter().take(count as usize) {
            let mut len = 0;
            if GetPackagePathByFullName(PCWSTR(full.0), &mut len, PWSTR::null())
                != ERROR_INSUFFICIENT_BUFFER
            {
                continue;
            }
            let mut root = vec![0u16; len as usize];
            if GetPackagePathByFullName(PCWSTR(full.0), &mut len, PWSTR(root.as_mut_ptr()))
                == ERROR_SUCCESS
            {
                let dir = PathBuf::from(String::from_utf16_lossy(
                    &root[..len.saturating_sub(1) as usize],
                ))
                .join("app/resources");
                if dir.join("codex.exe").is_file() {
                    return Some(dir);
                }
            }
        }
    }
    None
}
fn raw(h: &impl AsRawHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}
unsafe fn own(h: HANDLE) -> OwnedHandle {
    OwnedHandle::from_raw_handle(h.0)
}

fn standard_token() -> Result<Option<OwnedHandle>> {
    if !crate::ops::file_ops::elevated() {
        return Ok(None);
    }
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
            .map_err(|_| Error::Elevation)?;
        let token = own(token);
        let mut linked = TOKEN_LINKED_TOKEN::default();
        let mut len = 0;
        GetTokenInformation(
            raw(&token),
            TokenLinkedToken,
            Some(std::ptr::from_mut(&mut linked).cast()),
            size_of_val(&linked) as u32,
            &mut len,
        )
        .map_err(|_| Error::Elevation)?;
        let limited = own(linked.LinkedToken);
        let mut elevation = TOKEN_ELEVATION::default();
        GetTokenInformation(
            raw(&limited),
            TokenElevation,
            Some(std::ptr::from_mut(&mut elevation).cast()),
            size_of_val(&elevation) as u32,
            &mut len,
        )
        .map_err(|_| Error::Elevation)?;
        if elevation.TokenIsElevated != 0 {
            return Err(Error::Elevation);
        }
        Ok(Some(limited))
    }
}

fn command_line(app: &Path, args: &[&str]) -> Result<Vec<u16>> {
    // All options are constants except the validated model. No prompt, user
    // file names or credentials ever appear on the command line.
    let app = app.to_str().ok_or(Error::Start)?;
    let mut cmd = String::new();
    for arg in std::iter::once(app).chain(args.iter().copied()) {
        if arg.contains(['"', '\0']) || arg.ends_with('\\') {
            return Err(Error::InvalidModel);
        }
        if !cmd.is_empty() {
            cmd.push(' ')
        }
        cmd.push('"');
        cmd.push_str(arg);
        cmd.push('"');
    }
    Ok(cmd.encode_utf16().chain([0]).collect())
}

fn start(
    app: &Path,
    args: &[&str],
    cwd: &Path,
    handles: [HANDLE; 3],
) -> Result<(OwnedHandle, OwnedHandle)> {
    let token = standard_token()?;
    let mut line = command_line(app, args)?;
    let name = HSTRING::from(app.as_os_str());
    let cwd = HSTRING::from(cwd.as_os_str());
    let mut pi = PROCESS_INFORMATION::default();
    let si = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESTDHANDLES,
        hStdInput: handles[0],
        hStdOutput: handles[1],
        hStdError: handles[2],
        ..Default::default()
    };
    let flags = CREATE_SUSPENDED | CREATE_NO_WINDOW;
    unsafe {
        let job = own(CreateJobObjectW(None, PCWSTR::null()).map_err(|_| Error::Start)?);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            raw(&job),
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            size_of_val(&limits) as u32,
        )
        .map_err(|_| Error::Start)?;
        for h in handles {
            SetHandleInformation(h, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)
                .map_err(|_| Error::Start)?;
        }
        if let Some(user) = token {
            CreateProcessAsUserW(
                raw(&user),
                &name,
                PWSTR(line.as_mut_ptr()),
                None,
                None,
                true,
                flags,
                None,
                &cwd,
                &si,
                &mut pi,
            )
            .map_err(|_| Error::Elevation)?;
        } else {
            CreateProcessW(
                &name,
                PWSTR(line.as_mut_ptr()),
                None,
                None,
                true,
                flags,
                None,
                &cwd,
                &si,
                &mut pi,
            )
            .map_err(|_| Error::Start)?;
        }
        let process = own(pi.hProcess);
        let thread = own(pi.hThread);
        if AssignProcessToJobObject(raw(&job), raw(&process)).is_err()
            || ResumeThread(raw(&thread)) == u32::MAX
        {
            let _ = TerminateProcess(raw(&process), 1);
            return Err(Error::Start);
        }
        Ok((process, job))
    }
}

fn drain(mut pipe: io::PipeReader) -> Vec<u8> {
    let mut data = Vec::new();
    let _ = pipe
        .by_ref()
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut data);
    let _ = io::copy(&mut pipe, &mut io::sink());
    data
}

fn run(app: &Path, args: &[&str], cwd: &Path, input: &str, work: &Worker) -> Result<String> {
    let (stdin, mut writer) = io::pipe().map_err(|_| Error::Start)?;
    let (reader, stdout) = io::pipe().map_err(|_| Error::Start)?;
    let (errors, stderr) = io::pipe().map_err(|_| Error::Start)?;
    // Only the launch is serialized. No other Spicy agent may inherit
    // these pipe ends and keep a sibling's stdin or stdout open.
    static LAUNCH: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let (process, job) = {
        let _guard = LAUNCH.lock().map_err(|_| Error::Start)?;
        work.check()?;
        let result = start(app, args, cwd, [raw(&stdin), raw(&stdout), raw(&stderr)]);
        drop((stdin, stdout, stderr));
        result?
    };
    let input = input.as_bytes().to_owned();
    std::thread::spawn(move || {
        let _ = writer.write_all(&input);
    });
    let output = std::thread::spawn(move || drain(reader));
    let log = std::thread::spawn(move || drain(errors));
    let since = Instant::now();
    loop {
        work.check()?;
        if since.elapsed() > TIMEOUT {
            return Err(Error::Timeout);
        }
        match unsafe { WaitForSingleObject(raw(&process), 80) } {
            WAIT_OBJECT_0 => break,
            WAIT_TIMEOUT => continue,
            _ => return Err(Error::Start),
        }
    }
    drop(job);
    let mut code = 1;
    unsafe {
        GetExitCodeProcess(raw(&process), &mut code).map_err(|_| Error::Start)?;
    }
    let out = output.join().map_err(|_| Error::Start)?;
    let err = log.join().map_err(|_| Error::Start)?;
    if code != 0 {
        // Raw provider logs may contain sensitive metadata. Only return a category.
        let logs = format!(
            "{} {}",
            String::from_utf8_lossy(&err),
            String::from_utf8_lossy(&out)
        )
        .to_lowercase();
        return Err(
            if [
                "auth", "sign in", "login", "log in", "401", "403", "api key",
            ]
            .iter()
            .any(|s| logs.contains(s))
            {
                Error::NoLogin
            } else if logs.contains("429") || logs.contains("quota") {
                Error::Limit
            } else if logs.contains("unexpected argument") || logs.contains("unknown option") {
                Error::Start
            } else if logs.contains("model") && logs.contains("not found") {
                Error::InvalidModel
            } else {
                Error::Unavailable
            },
        );
    }
    if out.len() > LIMIT {
        return Err(Error::TooLarge);
    }
    String::from_utf8(out).map_err(|_| Error::InvalidAnswer)
}

pub(super) fn ask(agent: &Connection, prompt: &str, work: &Worker) -> Result<String> {
    let app = agent.executable.as_deref().ok_or(Error::Start)?;
    let cwd = tempfile::Builder::new()
        .prefix("Spicy-")
        .tempdir()
        .map_err(|_| Error::Start)?;
    let mut args = match agent.agent {
        Agent::Codex => vec![
            "exec",
            "--skip-git-repo-check",
            "--sandbox",
            "read-only",
            "--ephemeral",
            "--ignore-user-config",
            "--no-subagents",
            "--no-read-memories",
            "--web-search",
            "disabled",
            "--disable",
            "shell_tool",
            "--disable",
            "unified_exec",
            "--disable",
            "plugins",
            "--disable",
            "apps",
            "--disable",
            "hooks",
            "--color",
            "never",
        ],
        Agent::Claude => vec![
            "--print",
            "--output-format",
            "text",
            "--tools",
            "",
            "--safe-mode",
            "--strict-mcp-config",
            "--no-session-persistence",
            "--permission-mode",
            "dontAsk",
        ],
        Agent::Grok => vec![
            "--tools",
            "",
            "--deny",
            "*",
            "--permission-mode",
            "dontAsk",
            "--disable-web-search",
            "--no-subagents",
            "--max-turns",
            "1",
            "--output-format",
            "plain",
            "--prompt-file",
            "input.txt",
        ],
        _ => return Err(Error::Start),
    };
    if !agent.model.is_empty() {
        args.extend(["--model", &agent.model]);
    }
    if agent.agent == Agent::Codex {
        args.push("-");
    }
    let stdin = if agent.agent == Agent::Grok {
        std::fs::write(cwd.path().join("input.txt"), prompt).map_err(|_| Error::Start)?;
        ""
    } else {
        prompt
    };
    run(app, &args, cwd.path(), stdin, work)
}
