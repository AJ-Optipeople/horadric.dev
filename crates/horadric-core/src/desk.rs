//! The agent's desk: a second Windows session of the same user (a child
//! session), where sessions drive mouse and keyboard while the human
//! keeps their own. The pure half: the names and numbers its three parts
//! agree on. The window that shows it is `horadric_ui::desk::window`,
//! the helper that runs inside it `horadric_ui::desk::hand`, and the
//! `desk_` tools are in the binary's `desk.rs`. The plan is
//! `docs/plan/computer-use.md`.

/// The hand's port, on 127.0.0.1 only. It speaks the screen share's
/// protocol (`crate::screen_share`), plus `/apps` and `/launch`.
pub const PORT: u16 = 43121;

/// A dev instance's hand, so it serves beside the installed one.
pub const DEV_PORT: u16 = 43122;

/// The hand's token, in the state folder, written anew at each start.
pub const TOKEN_FILE: &str = "desk-token";

/// The file in the state folder that names the desk's Windows session
/// while the window is connected, see [`session_line`].
pub const SESSION_FILE: &str = "desk-session";

/// The HKCU RunOnce value that starts the hand at the desk's sign-in.
/// Explorer runs these last, after every other startup program and
/// startup task, which on a well stocked account is minutes after the
/// sign-in. It stays as the fallback to [`hand_task`].
pub const RUN_ONCE: &str = "HoradricDeskHand";

/// The scheduled task that starts the hand at the desk's sign-in. A
/// logon trigger for the user's own account fires in the session that
/// signs in, a child session too, seconds after the sign-in and before
/// Explorer's startup programs. Naming the user in the trigger and the
/// principal is what lets it be made without admin rights. `state_name`
/// is `horadric_hooks::state_name()`, so a dev instance has its own.
pub fn hand_task(state_name: &str) -> String {
    format!("Horadric desk hand ({state_name})")
}

/// The task's definition, in Task Scheduler's XML: at `user`'s sign-in
/// (`DOMAIN\name` or a SID), run `exe` with `args` in that session, with
/// no time limit and on battery too. Instances run side by side, so a
/// sign-in of the human's own, where the hand refuses, never holds back
/// the desk's.
pub fn hand_task_xml(user: &str, exe: &str, args: &str) -> String {
    let (user, exe, args) = (xml_text(user), xml_text(exe), xml_text(args));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Starts Horadric's helper in the agent's desk as it signs in. Horadric removes this task again once the helper answers.</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>{args}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

/// `text` safe inside an XML element.
fn xml_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// The port to reach the hand on.
pub fn port(dev: bool) -> u16 {
    if dev {
        DEV_PORT
    } else {
        PORT
    }
}

/// The Credential Manager name the desk's sign-in is kept under.
/// `state_name` is `horadric_hooks::state_name()`, so a dev instance has
/// its own. The user name is the account's sign-in name (the email of a
/// Microsoft account), the secret the password as UTF-8.
pub fn credential_target(state_name: &str) -> String {
    format!("Horadric desk ({state_name})")
}

/// What [`SESSION_FILE`] holds: the child session's id.
pub fn session_line(id: u32) -> String {
    format!("{id}\n")
}

/// The session id a [`SESSION_FILE`] names, if it is one.
pub fn read_session(text: &str) -> Option<u32> {
    text.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_file_reads_back() {
        assert_eq!(read_session(&session_line(7)), Some(7));
        assert_eq!(read_session(""), None);
        assert_eq!(read_session("seven"), None);
    }

    #[test]
    fn a_dev_instance_has_its_own_port_and_credential() {
        assert_ne!(port(true), port(false));
        assert_ne!(
            credential_target("Horadric"),
            credential_target("Horadric-dev")
        );
        assert_ne!(hand_task("Horadric"), hand_task("Horadric-dev"));
    }

    #[test]
    fn the_hand_task_runs_the_hand_at_the_users_own_sign_in() {
        let xml = hand_task_xml(
            r"AzureAD\Alexander Jønsby",
            r"C:\Users\A & B\horadric.exe",
            "desk hand --dev",
        );
        assert!(xml.contains(r"<UserId>AzureAD\Alexander Jønsby</UserId>"));
        assert_eq!(xml.matches("<UserId>").count(), 2, "trigger and principal");
        assert!(xml.contains(r"<Command>C:\Users\A &amp; B\horadric.exe</Command>"));
        assert!(xml.contains("<Arguments>desk hand --dev</Arguments>"));
        assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(xml.contains("<LogonType>InteractiveToken</LogonType>"));
    }

    #[test]
    fn xml_text_escapes_what_would_break_the_task() {
        assert_eq!(xml_text(r#"a<b>&"c""#), "a&lt;b&gt;&amp;&quot;c&quot;");
        assert_eq!(xml_text("plain æøå"), "plain æøå");
    }
}
