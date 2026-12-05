//! A spike, not part of Cineris: does the system's credential prompt on the
//! secure desktop keep what is typed into it from another program of the
//! same user, and can a program take back what was typed, to make the
//! approvals' key from it?
//!
//! Run on Windows by a person, from a terminal they opened themselves (not
//! through WSL's interop, which starts programs elevated). The checklist is
//! `docs/steps/signed-approvals/parts/secure-prompt.md`.
//!
//! - `secure-prompt-spike context` prints this process's integrity level,
//!   whether it is elevated, the input desktop now, and the policy that
//!   puts every credential prompt on the secure desktop.
//! - `secure-prompt-spike prompt VARIANT [--parent none]` shows the
//!   system's credential prompt, watches the input desktop while it is up,
//!   and says what came back: never the text typed, only its length and
//!   whether it is the test text, nor the account's name, only its length
//!   and whether it is this account's.
//! - `secure-prompt-spike listen [SECONDS] [--inject]`, in a second
//!   terminal, counts the keys a low-level keyboard hook and
//!   `GetAsyncKeyState` see, by input desktop, and with `--inject` tries to
//!   press F24 into whatever has the keyboard once a second.
//!
//! Nothing here writes a file, and nothing it prints names the account or
//! holds what was typed.

#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]
#![allow(
    clippy::disallowed_methods,
    reason = "a spike a person runs, outside the repository's tests: it polls with a real sleep and reads its own size"
)]

#[cfg(not(windows))]
fn main() {
    eprintln!("this spike runs on Windows only");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(win::main());
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    /// What the person is asked to type into the prompt: never a real
    /// password.
    const TEST_TEXT: &str = "spike-test-1234";

    const CREDUIWIN_GENERIC: u32 = 0x1;
    const CREDUIWIN_ENUMERATE_CURRENT_USER: u32 = 0x200;
    const CREDUIWIN_SECURE_PROMPT: u32 = 0x1000;
    const CRED_PACK_PROTECTED_CREDENTIALS: u32 = 0x1;

    const WH_KEYBOARD_LL: i32 = 13;
    const WM_KEYDOWN: usize = 0x100;
    const WM_SYSKEYDOWN: usize = 0x104;
    const WM_TIMER: u32 = 0x113;
    const LLKHF_INJECTED: u32 = 0x10;
    const DESKTOP_READOBJECTS: u32 = 0x1;
    const UOI_NAME: i32 = 2;
    const INPUT_KEYBOARD: u32 = 1;
    const KEYEVENTF_KEYUP: u32 = 0x2;
    const VK_F24: u16 = 0x87;
    const TOKEN_QUERY: u32 = 0x8;
    const TOKEN_ELEVATION_CLASS: i32 = 20;
    const TOKEN_INTEGRITY_LEVEL_CLASS: i32 = 25;
    const HKEY_LOCAL_MACHINE: isize = -2_147_483_646;
    const RRF_RT_REG_DWORD: u32 = 0x10;

    #[repr(C)]
    struct CREDUI_INFOW {
        cbSize: u32,
        hwndParent: isize,
        pszMessageText: *const u16,
        pszCaptionText: *const u16,
        hbmBanner: isize,
    }

    #[repr(C)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct MSG {
        hwnd: isize,
        message: u32,
        wParam: usize,
        lParam: isize,
        time: u32,
        pt: POINT,
        lPrivate: u32,
    }

    #[repr(C)]
    struct KBDLLHOOKSTRUCT {
        vkCode: u32,
        scanCode: u32,
        flags: u32,
        time: u32,
        dwExtraInfo: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KEYBDINPUT {
        wVk: u16,
        wScan: u16,
        dwFlags: u32,
        time: u32,
        dwExtraInfo: usize,
    }

    /// `INPUT` with its keyboard member: the union's largest member, the
    /// mouse's, is 8 bytes longer.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct INPUT {
        kind: u32,
        ki: KEYBDINPUT,
        _rest: [u8; 8],
    }

    #[repr(C)]
    struct SID_AND_ATTRIBUTES {
        Sid: *mut c_void,
        Attributes: u32,
    }

    #[link(name = "credui")]
    unsafe extern "system" {
        fn CredUIPromptForWindowsCredentialsW(
            info: *const CREDUI_INFOW,
            auth_error: u32,
            auth_package: *mut u32,
            in_buffer: *const c_void,
            in_size: u32,
            out_buffer: *mut *mut c_void,
            out_size: *mut u32,
            save: *mut i32,
            flags: u32,
        ) -> u32;
        fn CredUnPackAuthenticationBufferW(
            flags: u32,
            buffer: *const c_void,
            size: u32,
            user: *mut u16,
            user_len: *mut u32,
            domain: *mut u16,
            domain_len: *mut u32,
            password: *mut u16,
            password_len: *mut u32,
        ) -> i32;
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(memory: *const c_void);
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLastError() -> u32;
        fn GetModuleHandleW(name: *const u16) -> isize;
        fn GetConsoleWindow() -> isize;
        fn GetCurrentProcess() -> isize;
        fn CloseHandle(handle: isize) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> isize;
        fn CloseDesktop(desktop: isize) -> i32;
        fn GetUserObjectInformationW(
            object: isize,
            index: i32,
            info: *mut c_void,
            length: u32,
            needed: *mut u32,
        ) -> i32;
        fn SetWindowsHookExW(
            id: i32,
            hook: unsafe extern "system" fn(i32, usize, isize) -> isize,
            module: isize,
            thread: u32,
        ) -> isize;
        fn CallNextHookEx(hook: isize, code: i32, wparam: usize, lparam: isize) -> isize;
        fn UnhookWindowsHookEx(hook: isize) -> i32;
        fn GetMessageW(msg: *mut MSG, window: isize, first: u32, last: u32) -> i32;
        fn SetTimer(window: isize, id: usize, elapse: u32, function: *const c_void) -> usize;
        fn GetAsyncKeyState(key: i32) -> i16;
        fn SendInput(count: u32, inputs: *const INPUT, size: i32) -> u32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(process: isize, access: u32, token: *mut isize) -> i32;
        fn GetTokenInformation(
            token: isize,
            class: i32,
            info: *mut c_void,
            length: u32,
            needed: *mut u32,
        ) -> i32;
        fn GetSidSubAuthorityCount(sid: *mut c_void) -> *mut u8;
        fn GetSidSubAuthority(sid: *mut c_void, index: u32) -> *mut u32;
        fn RegGetValueW(
            key: isize,
            subkey: *const u16,
            value: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut c_void,
            size: *mut u32,
        ) -> u32;
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    fn until_nul(buffer: &[u16]) -> &[u16] {
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        &buffer[..end]
    }

    fn wipe(buffer: &mut [u16]) {
        for unit in buffer.iter_mut() {
            // SAFETY: a valid, aligned element of a live slice.
            unsafe { std::ptr::write_volatile(unit, 0) };
        }
    }

    /// The input desktop's name now, or why it could not be opened: a
    /// process of the user cannot open the secure desktop (`Winlogon`).
    fn input_desktop() -> String {
        // SAFETY: plain calls with a buffer of the length given.
        unsafe {
            let desktop = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
            if desktop == 0 {
                return format!("cannot be opened (error {})", GetLastError());
            }
            let mut name = [0u16; 256];
            let mut needed = 0u32;
            let read = GetUserObjectInformationW(
                desktop,
                UOI_NAME,
                name.as_mut_ptr().cast(),
                (name.len() * 2) as u32,
                &mut needed,
            );
            let error = GetLastError();
            CloseDesktop(desktop);
            if read == 0 {
                return format!("opened, its name unreadable (error {error})");
            }
            String::from_utf16_lossy(until_nul(&name))
        }
    }

    fn token_facts() -> String {
        // SAFETY: plain calls with buffers of the lengths given; the SID
        // read is inside the buffer the call filled.
        unsafe {
            let mut token = 0isize;
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return format!("the token cannot be opened (error {})", GetLastError());
            }
            let mut elevation = 0u32;
            let mut needed = 0u32;
            let elevated = if GetTokenInformation(
                token,
                TOKEN_ELEVATION_CLASS,
                (&mut elevation as *mut u32).cast(),
                4,
                &mut needed,
            ) != 0
            {
                if elevation != 0 { "yes" } else { "no" }
            } else {
                "unknown"
            };
            let mut buffer = [0u64; 64];
            let level = if GetTokenInformation(
                token,
                TOKEN_INTEGRITY_LEVEL_CLASS,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 8) as u32,
                &mut needed,
            ) != 0
            {
                let label = &*(buffer.as_ptr() as *const SID_AND_ATTRIBUTES);
                let count = *GetSidSubAuthorityCount(label.Sid);
                let rid = *GetSidSubAuthority(label.Sid, u32::from(count) - 1);
                match rid {
                    0x1000 => "low".to_owned(),
                    0x2000 => "medium".to_owned(),
                    0x2100 => "medium plus".to_owned(),
                    0x3000 => "high".to_owned(),
                    0x4000 => "system".to_owned(),
                    other => format!("{other:#x}"),
                }
            } else {
                format!("unknown (error {})", GetLastError())
            };
            CloseHandle(token);
            format!("integrity level {level}, elevated: {elevated}")
        }
    }

    fn secure_prompting_policy() -> String {
        let key = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\CredUI");
        let value = wide("EnableSecureCredentialPrompting");
        let mut data = 0u32;
        let mut size = 4u32;
        // SAFETY: a DWORD-sized buffer, its size given.
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut data as *mut u32).cast(),
                &mut size,
            )
        };
        match status {
            0 => format!("EnableSecureCredentialPrompting = {data}"),
            2 => "EnableSecureCredentialPrompting not set".to_owned(),
            other => format!("EnableSecureCredentialPrompting unreadable (error {other})"),
        }
    }

    fn context() {
        println!("this process: {}", token_facts());
        println!("input desktop now: {}", input_desktop());
        println!("policy: {}", secure_prompting_policy());
        println!(
            "Windows Terminal: {}",
            if std::env::var_os("WT_SESSION").is_some() { "yes" } else { "no" }
        );
        if let Ok(meta) = std::env::current_exe().and_then(std::fs::metadata) {
            println!("this program's size: {} bytes", meta.len());
        }
    }

    /// Watches the input desktop until told to stop, and gives each change
    /// with the milliseconds since `start`.
    fn watch(start: Instant, stop: Arc<AtomicBool>) -> Vec<(u128, String)> {
        let mut seen = Vec::new();
        let mut last = String::new();
        while !stop.load(Ordering::Relaxed) {
            let now = input_desktop();
            if now != last {
                seen.push((start.elapsed().as_millis(), now.clone()));
                last = now;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        seen
    }

    fn prompt(variant: &str, parent: bool) -> i32 {
        let flags = match variant {
            "secure" => CREDUIWIN_SECURE_PROMPT | CREDUIWIN_ENUMERATE_CURRENT_USER,
            "secure-any" => CREDUIWIN_SECURE_PROMPT,
            "plain" => CREDUIWIN_ENUMERATE_CURRENT_USER,
            "generic" => CREDUIWIN_GENERIC,
            "secure-generic" => CREDUIWIN_SECURE_PROMPT | CREDUIWIN_GENERIC,
            _ => {
                eprintln!(
                    "the variants: secure, secure-any, plain, generic, secure-generic"
                );
                return 2;
            }
        };
        context();
        println!("variant: {variant} (flags {flags:#x}), parent: {}", if parent { "the console's window" } else { "none" });
        let message = wide(&format!(
            "Cineris spike: type {TEST_TEXT} as the password. It is not your password; \
             type nothing else."
        ));
        let caption = wide("Cineris secure prompt spike");
        let info = CREDUI_INFOW {
            cbSize: std::mem::size_of::<CREDUI_INFOW>() as u32,
            // SAFETY: no arguments.
            hwndParent: if parent { unsafe { GetConsoleWindow() } } else { 0 },
            pszMessageText: message.as_ptr(),
            pszCaptionText: caption.as_ptr(),
            hbmBanner: 0,
        };
        let start = Instant::now();
        let stop = Arc::new(AtomicBool::new(false));
        let watcher = {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || watch(start, stop))
        };
        let mut package = 0u32;
        let mut out: *mut c_void = std::ptr::null_mut();
        let mut out_size = 0u32;
        let mut save = 0i32;
        // SAFETY: every pointer is to a live local; the out buffer is freed
        // below.
        let result = unsafe {
            CredUIPromptForWindowsCredentialsW(
                &info,
                0,
                &mut package,
                std::ptr::null(),
                0,
                &mut out,
                &mut out_size,
                &mut save,
                flags,
            )
        };
        let took = start.elapsed();
        stop.store(true, Ordering::Relaxed);
        let seen = watcher.join().unwrap_or_default();
        println!("the input desktop while the prompt was up:");
        for (at, name) in &seen {
            println!("  at {at} ms: {name}");
        }
        let what = match result {
            0 => "answered",
            1223 => "cancelled",
            87 => "invalid parameter",
            _ => "another error",
        };
        println!("result: {result} ({what}) after {} ms", took.as_millis());
        if result == 0 && !out.is_null() {
            println!("auth package: {package}, buffer: {out_size} bytes");
            unpack(out, out_size);
            // SAFETY: the buffer the prompt allocated, of the size it gave.
            unsafe {
                let bytes = std::slice::from_raw_parts_mut(out.cast::<u8>(), out_size as usize);
                for byte in bytes.iter_mut() {
                    std::ptr::write_volatile(byte, 0);
                }
                CoTaskMemFree(out);
            }
        }
        0
    }

    fn unpack(buffer: *mut c_void, size: u32) {
        let account = std::env::var("USERNAME").unwrap_or_default().to_lowercase();
        for (label, flags) in [
            ("unpacked with CRED_PACK_PROTECTED_CREDENTIALS", CRED_PACK_PROTECTED_CREDENTIALS),
            ("unpacked with no flag", 0),
        ] {
            let mut user = [0u16; 514];
            let mut user_len = user.len() as u32;
            let mut domain = [0u16; 338];
            let mut domain_len = domain.len() as u32;
            let mut password = [0u16; 1024];
            let mut password_len = password.len() as u32;
            // SAFETY: each buffer's length in characters is given.
            let unpacked = unsafe {
                CredUnPackAuthenticationBufferW(
                    flags,
                    buffer,
                    size,
                    user.as_mut_ptr(),
                    &mut user_len,
                    domain.as_mut_ptr(),
                    &mut domain_len,
                    password.as_mut_ptr(),
                    &mut password_len,
                )
            };
            if unpacked == 0 {
                // SAFETY: no arguments.
                println!("  {label}: refused (error {})", unsafe { GetLastError() });
                continue;
            }
            let typed = until_nul(&password);
            let is_test_text = String::from_utf16(typed).is_ok_and(|text| text == TEST_TEXT);
            let protected_form = typed.starts_with(&[u16::from(b'@'), u16::from(b'@')]);
            let name = String::from_utf16_lossy(until_nul(&user)).to_lowercase();
            let short_name = name.rsplit('\\').next().unwrap_or(&name).to_owned();
            println!(
                "  {label}: a password of {} characters, the test text: {}, in a protected \
                 form: {}; a user name of {} characters, this account's: {}; a domain of {} \
                 characters",
                typed.len(),
                if is_test_text { "yes" } else { "no" },
                if protected_form { "yes" } else { "no" },
                until_nul(&user).len(),
                if !account.is_empty() && short_name == account { "yes" } else { "no" },
                until_nul(&domain).len(),
            );
            wipe(&mut user);
            wipe(&mut domain);
            wipe(&mut password);
        }
    }

    static HOOK_KEYS: AtomicU32 = AtomicU32::new(0);
    static HOOK_INJECTED: AtomicU32 = AtomicU32::new(0);

    unsafe extern "system" fn hook(code: i32, wparam: usize, lparam: isize) -> isize {
        if code == 0 && (wparam == WM_KEYDOWN || wparam == WM_SYSKEYDOWN) {
            // SAFETY: for `WH_KEYBOARD_LL` the system passes a
            // `KBDLLHOOKSTRUCT` in `lparam`.
            let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
            if info.flags & LLKHF_INJECTED == 0 {
                HOOK_KEYS.fetch_add(1, Ordering::Relaxed);
            } else {
                HOOK_INJECTED.fetch_add(1, Ordering::Relaxed);
            }
        }
        // SAFETY: passes the call on, as a hook must.
        unsafe { CallNextHookEx(0, code, wparam, lparam) }
    }

    struct Period {
        desktop: String,
        from_ms: u128,
        to_ms: u128,
        hook_keys: u32,
        hook_injected: u32,
        async_presses: u32,
        injected: u32,
        injection_refused: u32,
        last_refusal: u32,
    }

    impl Period {
        fn new(desktop: String, at: u128) -> Self {
            Self {
                desktop,
                from_ms: at,
                to_ms: at,
                hook_keys: 0,
                hook_injected: 0,
                async_presses: 0,
                injected: 0,
                injection_refused: 0,
                last_refusal: 0,
            }
        }
    }

    fn press_f24() -> Result<(), u32> {
        let key = |flags| INPUT {
            kind: INPUT_KEYBOARD,
            ki: KEYBDINPUT { wVk: VK_F24, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 },
            _rest: [0; 8],
        };
        let inputs = [key(0), key(KEYEVENTF_KEYUP)];
        // SAFETY: two inputs of the size given.
        let sent = unsafe {
            SendInput(2, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32)
        };
        if sent == 2 { Ok(()) } else { Err(unsafe { GetLastError() }) }
    }

    fn listen(seconds: u64, inject: bool) -> i32 {
        assert_eq!(std::mem::size_of::<INPUT>(), 40, "INPUT's layout");
        context();
        println!("listening for {seconds} s{}", if inject { ", pressing F24 once a second" } else { "" });
        // SAFETY: a hook procedure of the right type, for this module.
        let hooked = unsafe {
            SetWindowsHookExW(WH_KEYBOARD_LL, hook, GetModuleHandleW(std::ptr::null()), 0)
        };
        if hooked == 0 {
            println!("the keyboard hook was refused (error {})", unsafe { GetLastError() });
        }
        // SAFETY: a thread timer, no window.
        unsafe { SetTimer(0, 0, 10, std::ptr::null()) };
        let start = Instant::now();
        let mut periods = vec![Period::new(input_desktop(), 0)];
        let mut was_down = [false; 256];
        let mut last_press = Instant::now();
        let (mut keys_before, mut injected_before) = (0, 0);
        let mut msg = MSG {
            hwnd: 0,
            message: 0,
            wParam: 0,
            lParam: 0,
            time: 0,
            pt: POINT { x: 0, y: 0 },
            lPrivate: 0,
        };
        // SAFETY: a live MSG; the hook runs inside this loop.
        while unsafe { GetMessageW(&mut msg, 0, 0, 0) } > 0 {
            if msg.message != WM_TIMER {
                continue;
            }
            let at = start.elapsed().as_millis();
            let keys = HOOK_KEYS.load(Ordering::Relaxed);
            let injected = HOOK_INJECTED.load(Ordering::Relaxed);
            let period = periods.last_mut().expect("one period at least");
            period.hook_keys += keys - keys_before;
            period.hook_injected += injected - injected_before;
            (keys_before, injected_before) = (keys, injected);
            for (key, was) in was_down.iter_mut().enumerate().skip(0x08).take(0xFF - 0x08) {
                // SAFETY: a virtual-key code.
                let down = unsafe { GetAsyncKeyState(key as i32) } as u16 & 0x8000 != 0;
                if down && !*was && key != usize::from(VK_F24) {
                    period.async_presses += 1;
                }
                *was = down;
            }
            if inject && last_press.elapsed() >= Duration::from_secs(1) {
                last_press = Instant::now();
                match press_f24() {
                    Ok(()) => period.injected += 1,
                    Err(error) => {
                        period.injection_refused += 1;
                        period.last_refusal = error;
                    }
                }
            }
            period.to_ms = at;
            let now = input_desktop();
            if now != period.desktop {
                periods.push(Period::new(now, at));
            }
            if start.elapsed() >= Duration::from_secs(seconds) {
                break;
            }
        }
        if hooked != 0 {
            // SAFETY: the hook set above.
            unsafe { UnhookWindowsHookEx(hooked) };
        }
        println!("by input desktop, in order:");
        for period in &periods {
            println!(
                "  {} ms to {} ms, {}: the hook saw {} keys typed ({} injected); \
                 GetAsyncKeyState saw {} presses; F24 pressed {} times, refused {} times{}",
                period.from_ms,
                period.to_ms,
                period.desktop,
                period.hook_keys,
                period.hook_injected,
                period.async_presses,
                period.injected,
                period.injection_refused,
                if period.injection_refused > 0 {
                    format!(" (last error {})", period.last_refusal)
                } else {
                    String::new()
                },
            );
        }
        0
    }

    pub(crate) fn main() -> i32 {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let flag = |name: &str| args.iter().any(|arg| arg == name);
        match args.first().map(String::as_str) {
            Some("context") => {
                context();
                0
            }
            Some("prompt") => match args.get(1) {
                Some(variant) => prompt(variant, !(flag("--parent") && flag("none"))),
                None => {
                    eprintln!("prompt VARIANT [--parent none]");
                    2
                }
            },
            Some("listen") => {
                let seconds = args
                    .get(1)
                    .and_then(|text| text.parse().ok())
                    .unwrap_or(60);
                listen(seconds, flag("--inject"))
            }
            _ => {
                eprintln!(
                    "secure-prompt-spike context | prompt VARIANT [--parent none] | listen \
                     [SECONDS] [--inject]"
                );
                2
            }
        }
    }
}
