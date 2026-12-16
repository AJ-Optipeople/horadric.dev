use super::*;
use crate::reflex::{self as rx, Refused, Win};
use crate::remote::parse_key;

/// A command in a few letters, so a table of phrasings reads at a glance.
fn short(r: Option<Command>) -> String {
    match r {
        None => "-".into(),
        Some(Command::Site { url, fresh, go }) => {
            let mut s = format!("site:{url}");
            match fresh {
                Fresh::Usual => {}
                Fresh::Tab => s.push_str(":tab"),
                Fresh::Window => s.push_str(":window"),
            }
            if go {
                s.push_str(":go");
            }
            s
        }
        Some(Command::Search { query, web }) => {
            format!("search:{query}{}", if web { ":web" } else { "" })
        }
        Some(Command::Launch(n)) => format!("start:{n}"),
        Some(Command::Press(k)) => format!("press:{k}"),
        Some(Command::Window(d)) => format!("win:{d:?}"),
    }
}

/// Phrasings as said, each with what it must come to.
const SAID: &[(&str, &str)] = &[
    // The human's own sentences, 2026-12-15: none was a reflex then.
    (
        "Open LinkedIn in a new browser window.",
        "site:https://www.linkedin.com:window",
    ),
    (
        "I need you to go to LinkedIn.com now.",
        "site:https://linkedin.com:go",
    ),
    // Sites, English.
    ("go to linkedin.com", "site:https://linkedin.com:go"),
    ("Go to LinkedIn.com.", "site:https://linkedin.com:go"),
    ("go to linkedin", "site:https://www.linkedin.com:go"),
    ("go to LinkedIn", "site:https://www.linkedin.com:go"),
    ("go to linked in", "site:https://www.linkedin.com:go"),
    ("open linkedin", "site:https://www.linkedin.com"),
    ("open LinkedIn.", "site:https://www.linkedin.com"),
    (
        "open linkedin in a new window",
        "site:https://www.linkedin.com:window",
    ),
    (
        "open linkedin in a new tab",
        "site:https://www.linkedin.com:tab",
    ),
    (
        "Open LinkedIn in a new browser tab.",
        "site:https://www.linkedin.com:tab",
    ),
    (
        "open linkedin in new tab",
        "site:https://www.linkedin.com:tab",
    ),
    (
        "open linkedin in the browser",
        "site:https://www.linkedin.com",
    ),
    (
        "go to linkedin in a new tab",
        "site:https://www.linkedin.com:tab",
    ),
    ("open the linkedin website", "site:https://www.linkedin.com"),
    (
        "go to linkedin's website",
        "site:https://www.linkedin.com:go",
    ),
    ("open youtube", "site:https://www.youtube.com"),
    ("Open YouTube.", "site:https://www.youtube.com"),
    ("open you tube", "site:https://www.youtube.com"),
    ("go to youtube", "site:https://www.youtube.com:go"),
    ("open gmail", "site:https://mail.google.com"),
    ("Open Gmail please.", "site:https://mail.google.com"),
    ("go to gmail", "site:https://mail.google.com:go"),
    ("open github", "site:https://github.com"),
    ("go to GitHub", "site:https://github.com:go"),
    ("open google", "site:https://www.google.com"),
    ("open google maps", "site:https://maps.google.com"),
    (
        "open google drive in a new window",
        "site:https://drive.google.com:window",
    ),
    ("open reddit", "site:https://www.reddit.com"),
    ("open wikipedia", "site:https://www.wikipedia.org"),
    ("take me to facebook", "site:https://www.facebook.com:go"),
    ("navigate to github.com", "site:https://github.com:go"),
    (
        "visit stackoverflow.com",
        "site:https://stackoverflow.com:go",
    ),
    ("go to www.dr.dk", "site:https://www.dr.dk:go"),
    ("go to dr.dk", "site:https://dr.dk:go"),
    ("open dr.dk", "site:https://dr.dk"),
    (
        "open https://example.com/a?b=1",
        "site:https://example.com/a?b=1",
    ),
    ("go to http://example.org", "site:http://example.org:go"),
    (
        "open github.com/anthropics",
        "site:https://github.com/anthropics",
    ),
    ("go to linkedin dot com", "site:https://linkedin.com:go"),
    (
        "go to example dot co dot uk",
        "site:https://example.co.uk:go",
    ),
    (
        "can you open linkedin.com for me",
        "site:https://linkedin.com",
    ),
    ("please go to linkedin.com", "site:https://linkedin.com:go"),
    ("okay, go to youtube.com", "site:https://youtube.com:go"),
    ("um go to github.com", "site:https://github.com:go"),
    ("hey hireling, open gmail", "site:https://mail.google.com"),
    (
        "could you go to netflix.com please",
        "site:https://netflix.com:go",
    ),
    ("I want you to open amazon.com", "site:https://amazon.com"),
    (
        "I'd like you to go to reddit.com",
        "site:https://reddit.com:go",
    ),
    (
        "go to linkedin.com right now",
        "site:https://linkedin.com:go",
    ),
    ("pull up linkedin", "site:https://www.linkedin.com"),
    ("open claude.ai", "site:https://claude.ai"),
    ("open chatgpt", "site:https://chatgpt.com"),
    (
        "open linkedin.com in a new window",
        "site:https://linkedin.com:window",
    ),
    // Sites, Danish.
    ("gå til linkedin", "site:https://www.linkedin.com:go"),
    ("Gå til LinkedIn.com.", "site:https://linkedin.com:go"),
    ("gå ind på dr.dk", "site:https://dr.dk:go"),
    ("gå på dr.dk", "site:https://dr.dk:go"),
    ("åbn linkedin", "site:https://www.linkedin.com"),
    (
        "åbn LinkedIn i et nyt vindue",
        "site:https://www.linkedin.com:window",
    ),
    (
        "åbn youtube i en ny fane",
        "site:https://www.youtube.com:tab",
    ),
    ("åben gmail", "site:https://mail.google.com"),
    ("kan du åbne github", "site:https://github.com"),
    ("kan du gå til borger.dk", "site:https://borger.dk:go"),
    (
        "vil du åbne dr.dk i et nyt vindue",
        "site:https://dr.dk:window",
    ),
    ("åbn e-boks.dk", "site:https://e-boks.dk"),
    ("gå til dr punktum dk", "site:https://dr.dk:go"),
    ("åbn linkedin i browseren", "site:https://www.linkedin.com"),
    ("åbn linkedins hjemmeside", "site:https://www.linkedin.com"),
    ("gå lige til youtube", "site:https://www.youtube.com:go"),
    ("øh åbn facebook", "site:https://www.facebook.com"),
    ("åbn youtube venligst", "site:https://www.youtube.com"),
    // Searches.
    (
        "google best pizza in aarhus",
        "search:best pizza in aarhus:web",
    ),
    (
        "Google the weather tomorrow.",
        "search:the weather tomorrow:web",
    ),
    (
        "search google for rust tutorials",
        "search:rust tutorials:web",
    ),
    (
        "search the web for cheap flights",
        "search:cheap flights:web",
    ),
    (
        "search for cheap flights to london",
        "search:cheap flights to london",
    ),
    ("search for salt and pepper", "search:salt and pepper"),
    ("look up the capital of peru", "search:the capital of peru"),
    ("can you google tom and jerry", "search:tom and jerry:web"),
    ("søg efter billige fly", "search:billige fly"),
    (
        "søg på google efter vejret i morgen",
        "search:vejret i morgen:web",
    ),
    (
        "google efter opskrift på boller",
        "search:opskrift på boller:web",
    ),
    ("søg efter brød og smør", "search:brød og smør"),
    // Programs.
    ("start notepad", "start:notepad"),
    ("Start Notepad.", "start:notepad"),
    ("launch spotify", "start:spotify"),
    ("start up outlook", "start:outlook"),
    ("fire up excel", "start:excel"),
    ("start the calculator", "start:calculator"),
    ("start file explorer", "start:file explorer"),
    ("launch windows terminal", "start:windows terminal"),
    ("open the notepad app", "start:notepad"),
    ("open the spotify app", "start:spotify"),
    ("open the program word", "start:word"),
    ("open the app settings", "start:settings"),
    ("start lommeregneren", "start:lommeregneren"),
    ("start word", "start:word"),
    ("åbn programmet excel", "start:excel"),
    ("åbn spotify appen", "start:spotify"),
    ("kan du starte notesblok", "start:notesblok"),
    ("start notepad plus plus", "start:notepad plus plus"),
    // "open Notepad" is the click reflex's, which looks in the window
    // first and then in the Start menu.
    ("open notepad", "-"),
    ("open settings", "-"),
    ("åbn indstillinger", "-"),
    // Keys and chords.
    ("press enter", "press:enter"),
    ("Press Enter.", "press:enter"),
    ("press the enter key", "press:enter"),
    ("hit enter", "press:enter"),
    ("press escape", "press:escape"),
    ("press esc", "press:escape"),
    ("press tab", "press:tab"),
    ("press space", "press:space"),
    ("press the spacebar", "press:space"),
    ("press backspace", "press:backspace"),
    ("press delete", "press:delete"),
    ("press page down", "press:pagedown"),
    ("press page up", "press:pageup"),
    ("press the down arrow", "press:down"),
    ("press arrow up", "press:up"),
    ("press F5", "press:f5"),
    ("press f 5", "press:f5"),
    ("press home", "press:home"),
    ("press end", "press:end"),
    ("press control s", "press:ctrl+s"),
    ("press ctrl+s", "press:ctrl+s"),
    ("press control shift t", "press:ctrl+shift+t"),
    ("press alt f4", "press:alt+f4"),
    ("press control plus s", "press:ctrl+s"),
    ("press control plus", "press:ctrl+plus"),
    ("control s", "press:ctrl+s"),
    ("Control S.", "press:ctrl+s"),
    ("ctrl c", "press:ctrl+c"),
    ("control shift escape", "press:ctrl+shift+escape"),
    ("alt tab", "press:alt+tab"),
    ("shift tab", "press:shift+tab"),
    ("tryk enter", "press:enter"),
    ("tryk på enter", "press:enter"),
    ("tryk på enter-tasten", "press:enter"),
    ("tryk escape", "press:escape"),
    ("tryk mellemrum", "press:space"),
    ("tryk på pil ned", "press:down"),
    ("tryk kontrol s", "press:ctrl+s"),
    ("tryk ctrl z", "press:ctrl+z"),
    ("press the windows key", "-"),
    ("press windows d", "-"),
    ("press control alt delete", "-"),
    ("press reply", "-"),
    ("press the reply button", "-"),
    ("enter", "-"),
    ("a", "-"),
    // Window and browser commands, English.
    ("minimize", "win:Minimize"),
    ("minimize this", "win:Minimize"),
    ("Minimize the window.", "win:Minimize"),
    ("minimise this window", "win:Minimize"),
    ("maximize", "win:Maximize"),
    ("maximize this window", "win:Maximize"),
    ("show desktop", "win:ShowDesktop"),
    ("show the desktop", "win:ShowDesktop"),
    ("go to the desktop", "win:ShowDesktop"),
    ("minimize everything", "win:ShowDesktop"),
    ("next tab", "win:NextTab"),
    ("go to the next tab", "win:NextTab"),
    ("switch to the next tab", "win:NextTab"),
    ("previous tab", "win:PreviousTab"),
    ("go to the previous tab", "win:PreviousTab"),
    ("new tab", "win:NewTab"),
    ("open a new tab", "win:NewTab"),
    ("Open a new tab, please.", "win:NewTab"),
    ("close tab", "win:CloseTab"),
    ("close this tab", "win:CloseTab"),
    ("reload", "win:Reload"),
    ("refresh", "win:Reload"),
    ("refresh the page", "win:Reload"),
    ("reload this page", "win:Reload"),
    ("go forward", "win:Forward"),
    ("copy", "win:Copy"),
    ("copy that", "win:Copy"),
    ("cut", "win:Cut"),
    ("paste", "win:Paste"),
    ("paste it", "win:Paste"),
    ("select all", "win:SelectAll"),
    ("Select all.", "win:SelectAll"),
    ("select everything", "win:SelectAll"),
    ("undo", "win:Undo"),
    ("undo that", "win:Undo"),
    ("redo", "win:Redo"),
    ("zoom in", "win:ZoomIn"),
    ("zoom out", "win:ZoomOut"),
    ("volume up", "win:VolumeUp"),
    ("turn the volume up", "win:VolumeUp"),
    ("turn up the volume", "win:VolumeUp"),
    ("louder", "win:VolumeUp"),
    ("volume down", "win:VolumeDown"),
    ("turn the volume down", "win:VolumeDown"),
    ("quieter", "win:VolumeDown"),
    ("mute the sound", "win:Mute"),
    ("mute audio", "win:Mute"),
    ("screenshot", "win:Screenshot"),
    ("take a screenshot", "win:Screenshot"),
    ("Take a screenshot please.", "win:Screenshot"),
    ("um, take a screenshot", "win:Screenshot"),
    // Window and browser commands, Danish.
    ("minimer", "win:Minimize"),
    ("minimer vinduet", "win:Minimize"),
    ("maksimer vinduet", "win:Maximize"),
    ("vis skrivebordet", "win:ShowDesktop"),
    ("gå til skrivebordet", "win:ShowDesktop"),
    ("næste fane", "win:NextTab"),
    ("forrige fane", "win:PreviousTab"),
    ("ny fane", "win:NewTab"),
    ("åbn en ny fane", "win:NewTab"),
    ("luk fanen", "win:CloseTab"),
    ("genindlæs siden", "win:Reload"),
    ("opdater siden", "win:Reload"),
    ("gå frem", "win:Forward"),
    ("kopier", "win:Copy"),
    ("kopiér det", "win:Copy"),
    ("klip det ud", "win:Cut"),
    ("sæt ind", "win:Paste"),
    ("indsæt", "win:Paste"),
    ("marker alt", "win:SelectAll"),
    ("fortryd", "win:Undo"),
    ("annuller fortryd", "win:Redo"),
    ("zoom ind", "win:ZoomIn"),
    ("zoom ud", "win:ZoomOut"),
    ("skru op for lyden", "win:VolumeUp"),
    ("skru ned", "win:VolumeDown"),
    ("slå lyden fra", "win:Mute"),
    ("sluk lyden", "win:Mute"),
    ("tag et skærmbillede", "win:Screenshot"),
    ("kan du lige tage et skærmbillede", "win:Screenshot"),
    ("kan du lige minimere vinduet", "win:Minimize"),
    // Never these: a second act, a name that is no site, a path, or a
    // command the click reflexes or the talker own.
    ("open the mail from Anna and reply", "-"),
    ("go to settings and turn off notifications", "-"),
    ("go to settings", "-"),
    ("open the inbox", "-"),
    ("open linkedin and send a message to Bo", "-"),
    ("open a new tab and go to linkedin", "-"),
    ("go to linkedin.com and log in", "-"),
    ("search for flights and book the cheapest", "-"),
    ("google cats and then open the first result", "-"),
    ("search for budget on this page", "-"),
    ("search for the invoice in my mail", "-"),
    ("søg efter fakturaen her", "-"),
    ("open notes.md", "-"),
    ("open setup.exe", "-"),
    ("open C:\\Windows\\System32\\cmd.exe", "-"),
    ("start C:\\tools\\x.exe", "-"),
    ("start cmd /c del everything", "-"),
    ("open javascript:alert(1)", "-"),
    ("open ftp://example.com", "-"),
    ("open file:///C:/x.html", "-"),
    ("go to user@evil.com", "-"),
    ("start the meeting and share my screen", "-"),
    ("go back", "-"),
    ("close this", "-"),
    ("next", "-"),
    ("mute", "-"),
    ("unmute", "-"),
    ("forward", "-"),
    ("click reply", "-"),
    ("switch to outlook", "-"),
    ("type hello", "-"),
    ("stop", "-"),
    ("what is the weather like", "-"),
    ("open the attachment in the mail from anna", "-"),
    ("", "-"),
];

#[test]
fn each_phrasing_comes_to_its_command() {
    let mut wrong = Vec::new();
    for (said, want) in SAID {
        let got = short(parse(said));
        if got != *want {
            wrong.push(format!("{said:?}: got {got}, want {want}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(SAID.len() >= 250, "{}", SAID.len());
}

#[test]
fn the_real_sentences_were_the_talkers_and_are_reflexes_now() {
    // The click grammar alone gave the first to an element search that
    // found nothing, and did not read the second at all.
    for said in [
        "Open LinkedIn in a new browser window.",
        "I need you to go to LinkedIn.com now.",
    ] {
        assert!(parse(said).is_some(), "{said}");
    }
    assert_eq!(rx::parse("I need you to go to LinkedIn.com now."), None);
}

#[test]
fn every_key_said_is_one_the_engine_presses() {
    for (said, want) in SAID {
        if let Some(Command::Press(k)) = parse(said) {
            assert!(parse_key(&k).is_ok(), "{said:?} gave {k}");
            assert!(want.starts_with("press:"));
        }
    }
    for d in [
        Deed::NextTab,
        Deed::PreviousTab,
        Deed::NewTab,
        Deed::CloseTab,
        Deed::Reload,
        Deed::Forward,
        Deed::Copy,
        Deed::Cut,
        Deed::Paste,
        Deed::SelectAll,
        Deed::Undo,
        Deed::Redo,
        Deed::ZoomIn,
        Deed::ZoomOut,
    ] {
        let k = d.keys().unwrap();
        assert!(parse_key(k).is_ok(), "{d:?}: {k}");
    }
    for d in [
        Deed::Minimize,
        Deed::Maximize,
        Deed::ShowDesktop,
        Deed::VolumeUp,
        Deed::VolumeDown,
        Deed::Mute,
        Deed::Screenshot,
    ] {
        assert_eq!(d.keys(), None, "{d:?} is done on Windows, not pressed");
    }
}

#[test]
fn an_address_is_http_or_https_and_a_plain_host() {
    assert_eq!(url_of("LinkedIn.com"), Some("https://linkedin.com".into()));
    assert_eq!(url_of("linkedin.com."), Some("https://linkedin.com".into()));
    assert_eq!(url_of("WWW.DR.DK"), Some("https://www.dr.dk".into()));
    assert_eq!(
        url_of("https://Example.com/Path?q=A"),
        Some("https://example.com/Path?q=A".into())
    );
    assert_eq!(
        url_of("http://intranet.corp"),
        Some("http://intranet.corp".into())
    );
    // A host said without a scheme needs an ending sites have.
    assert_eq!(url_of("intranet.corp"), None);
    for no in [
        "notes.md",
        "setup.exe",
        "archive.zip",
        "script.ps1",
        "run.bat",
        "linkedin",
        "file:///c:/x",
        "javascript:alert(1)",
        "ftp://example.com",
        "user@example.com",
        "https://user@example.com",
        "https://ex ample.com",
        "https://example.com/\"x",
        "-bad.com",
        "c:\\x\\y.com",
        "localhost:3000",
        "https://blåbær.dk",
    ] {
        assert_eq!(url_of(no), None, "{no}");
    }
}

#[test]
fn the_allow_rule_opens_only_web_addresses() {
    assert!(may_open("https://www.linkedin.com"));
    assert!(may_open("http://example.org/a?b=c#d"));
    for no in [
        "",
        "linkedin.com",
        "file:///C:/Windows/System32/cmd.exe",
        "C:\\Windows\\notepad.exe",
        "shell:AppsFolder\\x",
        "ms-settings:",
        "https://example.com --new-window",
        "https://example.com\" --x",
        "https://a@b.com",
        "https://example",
        "https://ex\u{0}ample.com",
    ] {
        assert!(!may_open(no), "{no:?}");
    }
    let long = format!("https://example.com/{}", "a".repeat(3000));
    assert!(!may_open(&long));
}

#[test]
fn a_search_is_one_address_however_it_is_worded() {
    assert_eq!(
        search_url("best pizza in Århus"),
        "https://www.google.com/search?q=best+pizza+in+%C3%85rhus"
    );
    assert_eq!(
        search_url("a&b=c \"d\""),
        "https://www.google.com/search?q=a%26b%3Dc+%22d%22"
    );
    assert!(may_open(&search_url("--new-window file:///c:/x")));
    assert!(!search_url("x y").contains(' '));
}

#[test]
fn an_address_is_shown_as_read() {
    assert_eq!(shown_url("https://www.linkedin.com"), "linkedin.com");
    assert_eq!(shown_url("https://linkedin.com/"), "linkedin.com");
    assert_eq!(shown_url("http://dr.dk/nyheder"), "dr.dk/nyheder");
}

#[test]
fn the_default_browser_is_known_by_its_command() {
    assert_eq!(
        exe_of_command(
            r#""C:\Program Files\Google\Chrome\Application\chrome.exe" --single-argument %1"#
        ),
        Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe".into())
    );
    assert_eq!(
        exe_of_command(r#""C:\Program Files\Mozilla Firefox\firefox.exe" -osint -url "%1""#),
        Some(r"C:\Program Files\Mozilla Firefox\firefox.exe".into())
    );
    assert_eq!(
        exe_of_command(r"C:\Apps\browser.exe %1"),
        Some(r"C:\Apps\browser.exe".into())
    );
    assert_eq!(exe_of_command(r#""browser.exe" %1"#), None);
    assert_eq!(exe_of_command(r#""C:\x\open.cmd" %1"#), None);
    assert_eq!(exe_of_command(""), None);
    assert_eq!(
        browser_of(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
        Some(Browser::Chromium)
    );
    assert_eq!(browser_of("msedge.exe"), Some(Browser::Chromium));
    assert_eq!(browser_of("MSEDGE.EXE"), Some(Browser::Chromium));
    assert_eq!(browser_of("firefox.exe"), Some(Browser::Firefox));
    assert_eq!(
        browser_of(r"C:\Opera\launcher.exe"),
        Some(Browser::Chromium)
    );
    assert_eq!(browser_of(r"C:\Other\launcher.exe"), None);
    assert_eq!(browser_of("OUTLOOK.EXE"), None);
    assert_eq!(browser_of("horadric.exe"), None);
    assert_eq!(browser_name("msedge.exe"), "Edge");
    assert_eq!(
        new_window_args(Browser::Chromium, "https://x.com"),
        ["--new-window", "https://x.com"]
    );
    assert_eq!(
        new_window_args(Browser::Firefox, "https://x.com"),
        ["-new-window", "https://x.com"]
    );
}

fn folder(name: &str, id: &str) -> StartApp {
    StartApp {
        name: name.into(),
        how: Starts::Folder(id.into()),
    }
}

fn exe(name: &str, path: &str) -> StartApp {
    StartApp {
        name: name.into(),
        how: Starts::Exe(path.into()),
    }
}

fn start_menu() -> Vec<StartApp> {
    vec![
        folder("Notepad", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"),
        folder(
            "Notepad++",
            r"{6D809377-6AF0-444B-8957-A3773F02200E}\Notepad++\notepad++.exe",
        ),
        folder(
            "Calculator",
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
        ),
        folder("File Explorer", "Microsoft.Windows.Explorer"),
        folder(
            "Settings",
            "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
        ),
        folder("Terminal", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"),
        folder("Outlook (classic)", "Microsoft.Office.OUTLOOK.EXE.15"),
        folder("Word", "Microsoft.Office.WINWORD.EXE.15"),
        folder("Excel", "Microsoft.Office.EXCEL.EXE.15"),
        folder("Spotify", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"),
        folder("Microsoft Edge", "MSEdge"),
        folder("Google Chrome", "Chrome"),
        folder(
            "Uninstall Spotify",
            r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\Spotify\uninstall.exe",
        ),
        folder(
            "Readme",
            r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\Tool\readme.txt",
        ),
        folder(
            "Tool helper",
            r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\Tool\helper.bat",
        ),
        folder("Help site", "https://example.com/help"),
        folder(
            "Horadric",
            r"C:\Users\x\AppData\Local\Horadric\horadric.exe",
        ),
        folder("Twin", "A.Twin_x!App"),
        folder("Twin", "B.Twin_y!App"),
        exe(
            "excel",
            r"C:\Program Files\Microsoft Office\root\Office16\EXCEL.EXE",
        ),
        exe("tool", r"C:\Tools\tool.exe"),
    ]
}

#[test]
fn a_program_is_found_by_its_start_menu_name_once() {
    let apps = start_menu();
    let found = |said: &str| find_app(said, &apps).map(|i| apps[i].name.clone());
    assert_eq!(found("notepad"), Ok("Notepad".into()));
    assert_eq!(found("notesblok"), Ok("Notepad".into()));
    assert_eq!(found("notepad plus plus"), Ok("Notepad++".into()));
    assert_eq!(found("calculator"), Ok("Calculator".into()));
    assert_eq!(found("lommeregneren"), Ok("Calculator".into()));
    assert_eq!(found("file explorer"), Ok("File Explorer".into()));
    assert_eq!(found("stifinder"), Ok("File Explorer".into()));
    assert_eq!(found("settings"), Ok("Settings".into()));
    assert_eq!(found("terminal"), Ok("Terminal".into()));
    assert_eq!(found("windows terminal"), Ok("Terminal".into()));
    assert_eq!(found("word"), Ok("Word".into()));
    assert_eq!(found("spotify"), Ok("Spotify".into()));
    assert_eq!(found("edge"), Ok("Microsoft Edge".into()));
    assert_eq!(found("chrome"), Ok("Google Chrome".into()));
    // In the brackets, only when nothing answers whole.
    assert_eq!(found("outlook"), Ok("Outlook (classic)".into()));
    // The Apps folder's entry before the App Paths key's of one name.
    assert_eq!(found("excel"), Ok("Excel".into()));
    assert_eq!(found("tool"), Ok("tool".into()));
    assert_eq!(found("twin"), Err(Refused::Ambiguous(2)));
    assert_eq!(found("no such program"), Err(Refused::NoTarget));
    assert_eq!(found("note"), Err(Refused::NoTarget));
    assert_eq!(found(""), Err(Refused::NoTarget));
}

#[test]
fn the_allow_rule_starts_only_programs_of_the_start_menu() {
    let apps = start_menu();
    let may = |name: &str| apps.iter().filter(|a| a.name == name).all(may_start);
    for yes in [
        "Notepad",
        "Notepad++",
        "Settings",
        "Outlook (classic)",
        "Google Chrome",
        "excel",
    ] {
        assert!(may(yes), "{yes}");
    }
    for no in [
        "Uninstall Spotify",
        "Readme",
        "Tool helper",
        "Help site",
        "Horadric",
    ] {
        assert!(!may(no), "{no}");
    }
    assert!(!may_start(&exe("x", "tool.exe")));
    assert!(!may_start(&exe("x", r"C:\x\run.cmd")));
    assert!(!may_start(&folder("x", "")));
    assert!(!may_start(&folder("Reset this PC", "Windows.Reset!App")));
}

fn win(title: &str, exe: &str) -> Win {
    Win {
        title: title.into(),
        exe: exe.into(),
    }
}

#[test]
fn a_program_that_runs_is_brought_forward_not_started() {
    let wins = [
        win("Program Manager", "explorer.exe"),
        win("notepad tips - Google Chrome", "chrome.exe"),
        win("Inbox - Outlook", "olk.exe"),
        win("*Notes.txt - Notepad", "Notepad.exe"),
        win("Lommeregner", "ApplicationFrameHost.exe"),
        win("Downloads", "explorer.exe"),
        win("Doc1 - Word", "WINWORD.EXE"),
        win("Spotify Premium", "Spotify.exe"),
    ];
    let apps = start_menu();
    let runs = |said: &str| running(said, None, &wins);
    assert_eq!(runs("notepad"), Some(3));
    assert_eq!(runs("outlook"), Some(2));
    assert_eq!(runs("calculator"), Some(4));
    assert_eq!(runs("file explorer"), Some(5));
    assert_eq!(runs("word"), Some(6));
    assert_eq!(runs("spotify"), Some(7));
    // A title that holds the name is no window of the program.
    assert_eq!(runs("excel"), None);
    assert_eq!(runs("settings"), None);
    // The desktop is not File Explorer.
    assert_eq!(running("file explorer", None, &wins[..2]), None);
    let pp = &apps[1];
    let w = [win("new 1 - Notepad++", "notepad++.exe")];
    assert_eq!(running("notepad plus plus", Some(pp), &w), Some(0));
}

#[test]
fn the_orb_says_what_was_heard() {
    assert_eq!(
        said_as(&parse("Open LinkedIn in a new browser window.").unwrap()),
        "open linkedin.com"
    );
    assert_eq!(said_as(&parse("press control s").unwrap()), "press ctrl+s");
    assert_eq!(said_as(&parse("next tab").unwrap()), "went to the next tab");
    assert_eq!(said_as(&parse("start notepad").unwrap()), "start notepad");
}
