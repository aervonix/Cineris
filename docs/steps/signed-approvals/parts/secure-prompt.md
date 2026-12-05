# The secure desktop's credential prompt: the spike and its checklist

Part of the signed approvals step's third pull request. The owner's yes of 2026-11-27: the system's credential prompt on the secure desktop is to be tried, and offered only if it holds.

## Why

On Windows, any program of the user's can attach to the harness's console and read the password as it is typed ([windows-console.md](windows-console.md), "What this leaves"). It can also read the keyboard through a low-level hook. Only a prompt the system draws outside every console, on a desktop no program of the user's can reach, would close that.

`CredUIPromptForWindowsCredentialsW` with `CREDUIWIN_SECURE_PROMPT` is documented to show its dialog on the secure desktop, as UAC's consent prompt does. Whether it does so on a current Windows, and whether it can carry the approvals' password at all, cannot be read from the documentation.

## The spike

The spike is a standalone program, never merged, kept on the branch `worktree-step-signed-approvals-secure-prompt-spike` (commit 4d489bcf) in `spikes/secure-prompt/`. It is about 700 lines, with no dependency but the standard library. It writes no file. What it prints never holds what was typed or the account's name: only lengths, and whether the text is the test text and the name the account's.

It has three commands:

- **`context`** prints:
  - the process's integrity level, and whether it is elevated;
  - the input desktop;
  - the policy `EnableSecureCredentialPrompting`, which puts every credential prompt on the secure desktop;
  - whether it runs in Windows Terminal;
  - its own size.
- **`prompt VARIANT [--parent none]`** shows the prompt, with the test text to type in its message. It watches the input desktop every 20 ms while the prompt is up, then unpacks what came back. The variants are:
  - `secure`: secure, the current user's tile only;
  - `secure-any`: secure, any account;
  - `plain`: the same dialog on the ordinary desktop;
  - `generic`: a plain user name and password;
  - `secure-generic`: which the documentation says is refused.
- **`listen [SECONDS] [--inject]`**, in a second terminal, does the following:
  - counts by input desktop the keys a low-level keyboard hook sees, and the presses `GetAsyncKeyState` sees;
  - with `--inject`, presses F24 once a second through `SendInput` (a key that types nothing), and counts whether each press was taken.

It is built for Windows with `cargo xwin build --release --target x86_64-pc-windows-msvc --manifest-path spikes/secure-prompt/Cargo.toml`, or on Windows with `cargo build --release` in that folder.

**It is not run from WSL** (whose interop starts Windows programs elevated) **nor on a runner** (which has no interactive desktop): a person runs it at the reference machine.

## What "holds" means

The prompt is offered only if all five hold:

1. **It is on the secure desktop.** While `prompt secure` is up, the input desktop is not `Default`: the watcher shows "cannot be opened (error 5)" or `Winlogon`. The person sees the screen dimmed, as for UAC.
2. **Another program of the user sees nothing typed into it.** `listen` sees no typed key and no press during the secure period, and sees the keys typed into `prompt plain`. That second count is the control that shows the listener works.
3. **Another program cannot type into it.** `listen --inject` has its F24 presses refused during the secure period.
4. **What was typed comes back to the harness.** The unpacked password is the test text, with one flag or the other, so the key can be made from it.
5. **It takes a password that is not the account's.** The prompt returns the test text, which is not the Windows password, without checking it against the account. A prompt that insists on the account's own password cannot carry the approvals' password.

**What the person sees is the owner's judgement**, beside the five: whether a dialog headed "Windows Security", showing the account's tile, reads as asking for the approvals' password once the message says so; or whether it teaches people to type a password into whatever looks like Windows.

## The checklist

At the reference machine, signed in as the owner's ordinary account. Copy `secure-prompt-spike.exe` into a folder of that account, and open two Windows Terminal tabs yourself. Type only the test text, `spike-test-1234`, into any prompt, never a real password.

- [ ] **Context.** `secure-prompt-spike context` says integrity level medium and not elevated. Write down the policy line and `winver`'s build.
- [ ] **Control.** In tab 2, `secure-prompt-spike listen 60 --inject`. In tab 1, `secure-prompt-spike prompt plain`: type the test text and press OK. The listener should count the keys and its F24 presses as taken (F24 types nothing into the field).
- [ ] **Secure.** In tab 2, `listen 60 --inject` again. In tab 1, `prompt secure`: note whether the screen dims, then type the test text and press OK.
  - **Secure, again.** The same with `prompt secure-any`.
- [ ] **What the dialog offers.** Which sign-in options the secure dialog shows (password, PIN, Windows Hello, a security key), and whether it can be left without answering (Cancel, Esc, Ctrl+Alt+Del).
- [ ] **Not the account's password.** The test text came back from `secure` (point 5): "the test text: yes".
- [ ] **Generic.** `prompt secure-generic`: the result is 87 (refused) or something else.
- [ ] **Parent window.** If a prompt does not appear, or appears behind the terminal: Cancel with Esc, run again with `--parent none`, and note which worked.
- [ ] **The policy, optional.** Only if `secure` stayed on the ordinary desktop, and only if the owner chooses: set `EnableSecureCredentialPrompting` to 1 as an administrator, run **Secure** again, and set it back. It changes every credential prompt on the machine.
- [ ] **The wording.** The owner's judgement of the dialog's wording, as above.

Paste each command's output under "Results". It holds no name and no password.

## Results

Not run yet. The owner runs the checklist with the session building this part.

| Point | Result |
|---|---|
| Windows build, policy | |
| 1. On the secure desktop | |
| 2. Keys unseen (hook, `GetAsyncKeyState`) | |
| 3. Injection refused | |
| 4. The text comes back | |
| 5. Not checked against the account | |
| What the dialog offers | |
| The owner's judgement of the wording | |

## What follows

- **If all five hold and the wording is acceptable,** a later change offers the prompt on Windows, at set-up and at every password. It goes through `windows-sys`'s `Win32_Security_Credentials` feature, after a row in `dependencies.md` for the feature. Its size is measured then: the dialog is the system's, so the harness's part is the calls alone.
- **If any fails,** the console residual stays as stated, and this record says which point failed.
- **Windows Hello** (the design's owner's call 7) is a separate question, and this spike does not answer it.
