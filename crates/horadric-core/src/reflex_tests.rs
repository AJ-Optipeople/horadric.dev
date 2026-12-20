use super::*;

/// A command in a few letters, so a table of phrasings reads at a glance.
fn short(c: Option<Command>) -> String {
    let t = |t: &Target| {
        let mut s = t.names.join("|");
        if let Some(r) = t.role {
            s.push_str(&format!("@{r:?}").to_lowercase());
        }
        s
    };
    match c {
        None => "-".into(),
        Some(Command::Click(x)) => format!("click:{}", t(&x)),
        Some(Command::Open(x)) => format!("open:{}", t(&x)),
        Some(Command::Next) => "next".into(),
        Some(Command::Previous) => "prev".into(),
        Some(Command::Scroll(Dir::Down)) => "scroll:down".into(),
        Some(Command::Scroll(Dir::Up)) => "scroll:up".into(),
        Some(Command::Type(s)) => format!("type:{s}"),
        Some(Command::Back) => "back".into(),
        Some(Command::Close) => "close".into(),
        Some(Command::SwitchTo(w)) => format!("switch:{w}"),
        Some(Command::Stop) => "stop".into(),
        Some(Command::Point(x)) => format!("point:{}", t(&x)),
        Some(Command::Show(x)) => format!("show:{}", t(&x)),
        Some(Command::Numbers(true)) => "numbers:on".into(),
        Some(Command::Numbers(false)) => "numbers:off".into(),
    }
}

/// Phrasings as said, each with what it must come to.
const SAID: &[(&str, &str)] = &[
    // English clicks.
    ("click reply", "click:reply"),
    ("Click Reply", "click:reply"),
    ("Click Reply.", "click:reply"),
    ("click on reply", "click:reply"),
    ("click on the reply button", "click:reply@button"),
    ("Click the Reply button.", "click:reply@button"),
    ("click \"Reply\"", "click:reply"),
    ("Click \u{201c}Reply\u{201d}.", "click:reply"),
    ("press reply", "click:reply"),
    ("press the reply button", "click:reply@button"),
    ("tap reply", "click:reply"),
    ("hit reply", "click:reply"),
    ("click reply all", "click:reply all"),
    ("click forward", "click:forward"),
    ("click the inbox folder", "click:inbox@folder"),
    ("click the calendar tab", "click:calendar@tab"),
    ("click the home tab", "click:home@tab"),
    ("click home", "click:home"),
    ("click the privacy link", "click:privacy@link"),
    ("click the file menu", "click:file@menu"),
    ("click the search box", "click:search@field"),
    ("click the remember me checkbox", "click:remember me@check"),
    ("select the second item", "click:second item"),
    ("choose large", "click:large"),
    ("click, um, reply", "click:reply"),
    ("click uh reply", "click:reply"),
    ("CLICK REPLY", "click:reply"),
    ("click re-ply", "click:re ply"),
    ("click Re&ply", "click:reply"),
    ("click don't save", "click:dont save"),
    ("click new email", "click:new email"),
    ("click the new mail icon", "click:new mail@button"),
    ("click", "-"),
    ("click the", "-"),
    ("click the button", "-"),
    ("click reply and then send", "-"),
    ("click reply then forward", "-"),
    ("click on the very first unread mail in the list", "-"),
    // Keys are the talker's.
    ("press enter", "-"),
    ("press Enter.", "-"),
    ("press escape", "-"),
    ("press tab", "-"),
    ("press ctrl+s", "-"),
    ("press control s", "-"),
    ("press F5", "-"),
    ("press page down", "-"),
    ("hit enter", "-"),
    ("press down", "-"),
    ("press home", "-"),
    // Opening.
    ("open inbox", "open:inbox"),
    ("Open the inbox.", "open:inbox"),
    ("open the inbox folder", "open:inbox@folder"),
    ("open up settings", "open:settings"),
    ("go to inbox", "open:inbox"),
    ("go to the sent items folder", "open:sent items@folder"),
    ("open budget.xlsx", "open:budget xlsx"),
    ("open the mail from bob and reply", "-"),
    ("show me drafts", "show:drafts"),
    // Next and previous.
    ("next", "next"),
    ("Next.", "next"),
    ("next one", "next"),
    ("the next one", "next"),
    ("next please", "next"),
    ("previous", "prev"),
    ("previous one", "prev"),
    ("click next", "click:next|næste"),
    ("click previous", "click:previous|forrige"),
    ("next page", "-"),
    // Scrolling.
    ("scroll down", "scroll:down"),
    ("Scroll down.", "scroll:down"),
    ("scroll up", "scroll:up"),
    ("scroll down a bit", "scroll:down"),
    ("scroll down a little", "scroll:down"),
    ("scroll up some more", "scroll:up"),
    ("scroll the page down", "scroll:down"),
    ("scroll down further", "scroll:down"),
    ("scroll the list up", "scroll:up"),
    ("page down", "scroll:down"),
    ("page up", "scroll:up"),
    ("scroll", "-"),
    ("scroll down and up", "-"),
    ("scroll down to the bottom", "-"),
    ("scroll left", "-"),
    ("down", "-"),
    // Typing keeps the words as written.
    ("type hello", "type:hello"),
    ("Type Hello.", "type:Hello"),
    ("type Hello, world.", "type:Hello, world"),
    (
        "type I'll be there at 5. See you.",
        "type:I'll be there at 5. See you.",
    ),
    ("type \"Thanks, Bob\"", "type:Thanks, Bob"),
    ("type: invoice 42", "type:invoice 42"),
    ("type in Copenhagen", "type:Copenhagen"),
    ("write Dear Anna", "type:Dear Anna"),
    ("type thanks", "type:thanks"),
    ("type stop", "type:stop"),
    ("type send", "type:send"),
    ("please type hello please", "type:hello please"),
    ("um type hello", "type:hello"),
    ("type", "-"),
    ("type.", "-"),
    ("dictate meeting at noon", "type:meeting at noon"),
    // A second act after the text is the talker's, never typed as words.
    ("type my password and press enter", "-"),
    ("type hello then press enter", "-"),
    ("type hello, and then hit return", "-"),
    ("type hello and send", "-"),
    ("type hello and click send", "-"),
    ("skriv hej og tryk enter", "-"),
    ("skriv hej og send", "-"),
    ("type bread and butter", "type:bread and butter"),
    ("skriv brød og smør", "type:brød og smør"),
    // Back.
    ("back", "back"),
    ("go back", "back"),
    ("Go back.", "back"),
    ("navigate back", "back"),
    ("go back please", "back"),
    ("click back", "click:back|tilbage"),
    ("go back two pages", "-"),
    // Close.
    ("close", "close"),
    ("close this", "close"),
    ("Close this.", "close"),
    ("close it", "close"),
    ("close the window", "close"),
    ("close this window", "close"),
    ("close the dialog", "close"),
    ("close the pop-up", "close"),
    ("close the popup", "close"),
    ("close outlook", "-"),
    ("close everything", "-"),
    // Switch.
    ("switch to outlook", "switch:outlook"),
    ("Switch to Outlook.", "switch:outlook"),
    ("switch to the browser", "switch:browser"),
    ("change to excel", "switch:excel"),
    ("bring up teams", "switch:teams"),
    ("switch to", "-"),
    ("switch to outlook and click reply", "-"),
    // Stop.
    ("stop", "stop"),
    ("Stop!", "stop"),
    ("STOP.", "stop"),
    ("stop it", "stop"),
    ("stop that", "stop"),
    ("stop stop", "stop"),
    ("stop stop stop", "stop"),
    ("no stop", "stop"),
    ("halt", "stop"),
    ("stop the music", "-"),
    // Not commands at all.
    ("", "-"),
    ("   ", "-"),
    ("um", "-"),
    ("please", "-"),
    ("what is on my screen", "-"),
    ("send the mail to Bob", "-"),
    ("reply to Anna and say yes", "-"),
    ("delete this", "-"),
    ("save", "-"),
    ("find the invoice from March", "-"),
    ("can you help me", "-"),
    ("hello", "-"),
    ("thanks", "-"),
    // Danish.
    ("klik på svar", "click:svar"),
    ("Klik på Svar.", "click:svar"),
    ("klik svar", "click:svar"),
    ("klikke på svar", "click:svar"),
    ("tryk på svar", "click:svar"),
    ("tryk svar", "click:svar"),
    ("klik på svar alle", "click:svar alle"),
    ("klik på videresend", "click:videresend"),
    ("klik på knappen svar", "click:knappen svar"),
    ("klik på svar knappen", "click:svar@button"),
    ("klik på indbakke mappen", "click:indbakke@folder"),
    ("klik på kalender fanen", "click:kalender@tab"),
    ("klik på den røde knap", "click:røde@button"),
    ("vælg den anden", "click:anden"),
    ("klik på svar og send", "-"),
    ("tryk på enter", "-"),
    ("tryk enter", "-"),
    ("åbn indbakke", "open:indbakke"),
    ("Åbn indbakken.", "open:indbakken"),
    ("åben indbakken", "open:indbakken"),
    ("åbne indstillinger", "open:indstillinger"),
    ("gå til indbakken", "open:indbakken"),
    ("gå ind på kladder", "open:kladder"),
    ("vis kladder", "open:kladder"),
    ("næste", "next"),
    ("Næste.", "next"),
    ("den næste", "next"),
    ("næste tak", "next"),
    ("forrige", "prev"),
    ("den forrige", "prev"),
    ("klik på næste", "click:next|næste"),
    ("rul ned", "scroll:down"),
    ("Rul ned.", "scroll:down"),
    ("rul op", "scroll:up"),
    ("rul lidt ned", "scroll:down"),
    ("rul lidt mere op", "scroll:up"),
    ("rul siden ned", "scroll:down"),
    ("scroll ned", "scroll:down"),
    ("scroll op", "scroll:up"),
    ("rul", "-"),
    ("skriv hej", "type:hej"),
    ("Skriv Hej Anna.", "type:Hej Anna"),
    ("skriv ind København", "type:København"),
    (
        "skriv mødet er flyttet til 14",
        "type:mødet er flyttet til 14",
    ),
    ("tilbage", "back"),
    ("gå tilbage", "back"),
    ("Gå tilbage.", "back"),
    ("klik på tilbage", "click:back|tilbage"),
    ("luk", "close"),
    ("luk den", "close"),
    ("luk det her", "close"),
    ("luk den her", "close"),
    ("luk vinduet", "close"),
    ("Luk vinduet.", "close"),
    ("luk dialogen", "close"),
    ("luk outlook", "-"),
    ("skift til outlook", "switch:outlook"),
    ("Skift til Outlook.", "switch:outlook"),
    ("skift til stifinder", "switch:stifinder"),
    ("stands", "stop"),
    ("Stands!", "stop"),
    ("stop det", "stop"),
    ("nej stop", "stop"),
    ("hold op", "stop"),
    ("send mailen", "-"),
    ("slet den", "-"),
    ("hvad står der", "-"),
    ("svar Anna at det er fint", "-"),
];

#[test]
fn said_table() {
    let mut wrong = Vec::new();
    for (said, want) in SAID {
        let got = short(parse(said));
        if got != *want {
            wrong.push(format!("{said:?}: got {got}, want {want}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same commands wrapped in what a recogniser and a polite human add
/// round them. Typing is left out: its text is taken as said, tail and
/// case and all.
#[test]
fn said_with_noise() {
    let english: &[(&str, &str)] = &[
        ("click reply", "click:reply"),
        ("open the inbox", "open:inbox"),
        ("scroll down", "scroll:down"),
        ("scroll up a bit", "scroll:up"),
        ("go back", "back"),
        ("next", "next"),
        ("close this", "close"),
        ("switch to outlook", "switch:outlook"),
        ("stop", "stop"),
        ("press the reply button", "click:reply@button"),
        ("press enter", "-"),
        ("click reply and send", "-"),
    ];
    let danish: &[(&str, &str)] = &[
        ("klik på svar", "click:svar"),
        ("åbn indbakken", "open:indbakken"),
        ("rul ned", "scroll:down"),
        ("gå tilbage", "back"),
        ("næste", "next"),
        ("luk det her", "close"),
        ("skift til outlook", "switch:outlook"),
        ("tryk på enter", "-"),
    ];
    let en_lead = [
        "",
        "um ",
        "Uh, ",
        "Okay, ",
        "okay so ",
        "please ",
        "Can you ",
        "could you please ",
        "Hey, ",
        "now ",
        "just ",
        "go ahead and ",
    ];
    let en_tail = [
        "", ".", "!", "?", " please", " please.", ", thanks", " now", " for me",
    ];
    let da_lead = [
        "",
        "øh ",
        "Øhm, ",
        "kan du ",
        "vil du lige ",
        "Okay, ",
        "så ",
        "gider du ",
    ];
    let da_tail = ["", ".", "!", " tak", " lige", ", tak.", " for mig", " nu"];
    let cases: [&dyn Fn(&str) -> String; 3] = [&|s| s.to_string(), &|s| s.to_uppercase(), &|s| {
        let mut c = s.chars();
        c.next()
            .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
    }];
    let mut wrong = Vec::new();
    let mut n = 0;
    let mut run = |table: &[(&str, &str)], lead: &[&str], tail: &[&str]| {
        for (core, want) in table {
            for l in lead {
                for t in tail {
                    for case in cases {
                        let said = case(&format!("{l}{core}{t}"));
                        n += 1;
                        let got = short(parse(&said));
                        if got != *want {
                            wrong.push(format!("{said:?}: got {got}, want {want}"));
                        }
                    }
                }
            }
        }
    };
    run(english, &en_lead, &en_tail);
    run(danish, &da_lead, &da_tail);
    assert!(n > 1000, "only {n} phrasings");
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

fn el(name: &str, role: &str) -> Element {
    Element {
        name: name.into(),
        role: role.into(),
        ref_id: Some(format!("e{}", name.len())),
        enabled: true,
        on_screen: true,
    }
}

fn front(els: &[Element]) -> Front {
    Front {
        title: "Inbox - Outlook".into(),
        elements: els.to_vec(),
        ..Front::default()
    }
}

fn act(said: &str, els: &[Element]) -> Result<Act, Refused> {
    let cmd = parse(said).expect("a command");
    decide(&cmd, &front(els), &[])
}

fn outlook() -> Vec<Element> {
    vec![
        el("Reply", "Button"),
        el("Reply all", "Button"),
        el("Forward", "Button"),
        el("Send", "Button"),
        el("Delete", "Button"),
        el("Inbox (3)", "TreeItem"),
        el("Sent Items", "TreeItem"),
        el("Drafts", "TreeItem"),
        el("Home", "TabItem"),
        el("View", "TabItem"),
        el("Calendar", "Button"),
        el("Reply", "Text"),
        el("Mail from Anna", "ListItem"),
        el("Next", "Button"),
        el("Search", "Edit"),
    ]
}

#[test]
fn clicks_the_one_whole_name() {
    let els = outlook();
    assert_eq!(
        act("click reply", &els),
        Ok(Act::Click {
            element: 0,
            double: false
        })
    );
    assert_eq!(
        act("click reply all", &els),
        Ok(Act::Click {
            element: 1,
            double: false
        })
    );
    assert_eq!(
        act("Click Forward.", &els),
        Ok(Act::Click {
            element: 2,
            double: false
        })
    );
    assert_eq!(
        act("next", &els),
        Ok(Act::Click {
            element: 13,
            double: false
        })
    );
    assert_eq!(
        act("næste", &els),
        Ok(Act::Click {
            element: 13,
            double: false
        })
    );
    assert_eq!(
        act("click the search box", &els),
        Ok(Act::Click {
            element: 14,
            double: false
        })
    );
}

#[test]
fn never_a_part_of_a_name() {
    let els = outlook();
    assert_eq!(act("click rep", &els), Err(Refused::NoTarget));
    assert_eq!(act("click mail", &els), Err(Refused::NoTarget));
    assert_eq!(act("click sent", &els), Err(Refused::NoTarget));
}

#[test]
fn a_count_or_a_key_hint_is_left_out_only_when_nothing_else_fits() {
    let els = outlook();
    assert_eq!(
        act("open inbox", &els),
        Ok(Act::Click {
            element: 5,
            double: false
        })
    );
    let els = vec![
        el("Reply (Ctrl+R)", "Button"),
        el("Inbox 3 unread", "TreeItem"),
    ];
    assert_eq!(
        act("click reply", &els),
        Ok(Act::Click {
            element: 0,
            double: false
        })
    );
    assert_eq!(
        act("open inbox", &els),
        Ok(Act::Click {
            element: 1,
            double: false
        })
    );
    // The exact name wins over the loose one, so this is not two.
    let els = vec![el("Inbox (3)", "TreeItem"), el("Inbox", "TreeItem")];
    assert_eq!(
        act("open inbox", &els),
        Ok(Act::Click {
            element: 1,
            double: false
        })
    );
}

#[test]
fn two_of_a_name_go_to_the_talker() {
    let els = vec![
        el("Close", "Button"),
        el("Close", "Button"),
        el("OK", "Button"),
    ];
    assert_eq!(act("click close", &els), Err(Refused::Ambiguous(2)));
    let els = vec![el("New", "Button"), el("new", "MenuItem")];
    assert_eq!(act("click new", &els), Err(Refused::Ambiguous(2)));
}

#[test]
fn a_role_said_may_leave_one() {
    let els = vec![el("Inbox", "TreeItem"), el("Inbox", "Button")];
    assert_eq!(act("click inbox", &els), Err(Refused::Ambiguous(2)));
    assert_eq!(
        act("click the inbox folder", &els),
        Ok(Act::Click {
            element: 0,
            double: false
        })
    );
    assert_eq!(
        act("click the inbox button", &els),
        Ok(Act::Click {
            element: 1,
            double: false
        })
    );
    // A role that fits neither leaves both.
    assert_eq!(act("click the inbox tab", &els), Err(Refused::Ambiguous(2)));
}

#[test]
fn a_name_with_its_role_word_in_it_is_tried_whole_first() {
    let els = vec![el("Back button", "Button"), el("Back", "Button")];
    assert_eq!(
        act("click the back button", &els),
        Ok(Act::Click {
            element: 0,
            double: false
        })
    );
}

#[test]
fn only_what_can_be_acted_on_counts() {
    // The text "Reply" beside the button is no second Reply.
    let els = vec![
        el("Reply", "Text"),
        el("Reply", "Button"),
        el("Reply", "Pane"),
    ];
    assert_eq!(
        act("click reply", &els),
        Ok(Act::Click {
            element: 1,
            double: false
        })
    );
    let els = vec![el("Reply", "Text")];
    assert_eq!(act("click reply", &els), Err(Refused::NoTarget));
    // A field can be clicked into but is not opened.
    let els = vec![el("Search", "Edit")];
    assert_eq!(act("open search", &els), Err(Refused::NoTarget));
}

#[test]
fn off_screen_counts_only_without_a_ref() {
    let mut hidden = el("Reply", "Button");
    hidden.on_screen = false;
    let els = vec![hidden.clone(), el("Reply", "Button")];
    assert_eq!(
        act("click reply", &els),
        Ok(Act::Click {
            element: 1,
            double: false
        })
    );
    // By name the engine takes the first Reply it finds, which may be the
    // hidden one, so both count.
    let mut by_name = el("Reply", "Button");
    by_name.ref_id = None;
    hidden.ref_id = None;
    let els = vec![hidden, by_name];
    assert_eq!(act("click reply", &els), Err(Refused::Ambiguous(2)));
}

#[test]
fn a_disabled_target_is_not_clicked() {
    let mut off = el("Reply", "Button");
    off.enabled = false;
    assert_eq!(act("click reply", &[off]), Err(Refused::Disabled));
}

#[test]
fn nothing_risky_is_a_reflex() {
    let els = outlook();
    for said in [
        "click send",
        "Click Send.",
        "press the send button",
        "click delete",
        "klik på send",
        "klik på slet",
        "click save",
        "klik på gem",
        "click apply",
        "click submit",
        "click pay now",
        "click buy",
        "click publish",
        "click post",
        "klik på betal",
        "click OK",
        "click yes",
        "klik på ja",
        "open delete",
        "click stop",
    ] {
        let got = act(said, &els);
        assert!(
            matches!(got, Err(Refused::Risky(_))),
            "{said:?} gave {got:?}"
        );
    }
}

#[test]
fn a_permission_is_never_given_by_reflex() {
    let els = vec![
        el("Allow", "Button"),
        el("Tillad", "Button"),
        el("Continue", "Button"),
        el("Turn off", "Button"),
    ];
    for said in [
        "click allow",
        "klik på tillad",
        "click continue",
        "click turn off",
    ] {
        let got = act(said, &els);
        assert!(
            matches!(got, Err(Refused::Risky(_))),
            "{said:?} gave {got:?}"
        );
    }
}

#[test]
fn risky_words_are_whole_words_split_where_the_case_turns() {
    assert_eq!(risky("btnSend"), Some("send".into()));
    assert_eq!(risky("Send now"), Some("send".into()));
    assert_eq!(risky("Sender"), None);
    assert_eq!(risky("Information"), None);
    assert_eq!(risky("Reply all"), None);
    assert_eq!(risky("Slå op"), Some("slå op".into()));
    assert_eq!(risky("Slet"), Some("slet".into()));
}

#[test]
fn the_wider_judgement_is_asked_too() {
    // Words only the Hireling's wider list holds.
    let els = vec![el("Videresend", "Button"), el("Subscribe", "Button")];
    assert!(matches!(
        act("klik på videresend", &els),
        Err(Refused::Risky(_))
    ));
    assert!(matches!(
        act("click subscribe", &els),
        Err(Refused::Risky(_))
    ));
}

#[test]
fn closing_an_unsaved_document_is_the_talkers() {
    let cmd = parse("close this").unwrap();
    let mut f = front(&[]);
    assert_eq!(decide(&cmd, &f, &[]), Ok(Act::Keys("ctrl+w")));
    f.title = "*Notes.txt - Notepad".into();
    assert!(matches!(decide(&cmd, &f, &[]), Err(Refused::Risky(_))));
    assert_eq!(decide_with(&cmd, &f, &[], true), Ok(Act::Keys("ctrl+w")));
}

#[test]
fn with_no_question_set_a_risky_target_is_a_reflex_but_still_only_one() {
    let els = outlook();
    let sure = |said: &str| decide_with(&parse(said).unwrap(), &front(&els), &[], true);
    assert!(matches!(sure("click send"), Ok(Act::Click { .. })));
    assert!(matches!(sure("click delete"), Ok(Act::Click { .. })));
    let two = [el("Send", "Button"), el("Send", "MenuItem")];
    let got = decide_with(&parse("click send").unwrap(), &front(&two), &[], true);
    assert_eq!(got, Err(Refused::Ambiguous(2)));
    let mut off = el("Send", "Button");
    off.enabled = false;
    let got = decide_with(&parse("click send").unwrap(), &front(&[off]), &[], true);
    assert_eq!(got, Err(Refused::Disabled));
}

#[test]
fn opening_a_list_item_is_a_double_click_but_never_a_program() {
    let els = vec![
        el("budget.xlsx", "ListItem"),
        el("setup.exe", "ListItem"),
        el("Settings", "Button"),
        el("Notes", "TreeItem"),
    ];
    assert_eq!(
        act("open budget.xlsx", &els),
        Ok(Act::Click {
            element: 0,
            double: true
        })
    );
    assert_eq!(act("open setup.exe", &els), Err(Refused::Runs));
    assert_eq!(
        act("open settings", &els),
        Ok(Act::Click {
            element: 2,
            double: false
        })
    );
    assert_eq!(
        act("open notes", &els),
        Ok(Act::Click {
            element: 3,
            double: false
        })
    );
    // A click on it only selects it, which runs nothing.
    assert_eq!(
        act("click setup.exe", &els),
        Ok(Act::Click {
            element: 1,
            double: false
        })
    );
}

#[test]
fn commands_with_no_target_act_without_elements() {
    assert_eq!(act("scroll down", &[]), Ok(Act::Scroll(Dir::Down)));
    assert_eq!(act("rul op", &[]), Ok(Act::Scroll(Dir::Up)));
    assert_eq!(act("go back", &[]), Ok(Act::Keys("alt+left")));
    assert_eq!(act("luk", &[]), Ok(Act::Keys("ctrl+w")));
    assert_eq!(act("type Hej Anna.", &[]), Ok(Act::Type("Hej Anna".into())));
    assert_eq!(act("stop", &[]), Ok(Act::Stop));
    assert_eq!(act("click reply", &[]), Err(Refused::NoTarget));
}

fn win(title: &str, exe: &str) -> Win {
    Win {
        title: title.into(),
        exe: exe.into(),
    }
}

#[test]
fn switching_finds_one_window() {
    let wins = vec![
        win("Inbox - anna@acme.com - Outlook", "OUTLOOK.EXE"),
        win("Budget.xlsx - Excel", "EXCEL.EXE"),
        win("Report.docx - Word", "WINWORD.EXE"),
        win("Downloads", "explorer.exe"),
        win("Notes - Notepad", "Notepad.exe"),
        win("Plan - Notepad", "Notepad.exe"),
    ];
    let sw = |said: &str| decide(&parse(said).unwrap(), &Front::default(), &wins);
    assert_eq!(sw("switch to outlook"), Ok(Act::Switch(0)));
    assert_eq!(sw("switch to excel"), Ok(Act::Switch(1)));
    assert_eq!(sw("switch to word"), Ok(Act::Switch(2)));
    assert_eq!(sw("skift til stifinder"), Ok(Act::Switch(3)));
    assert_eq!(sw("switch to budget"), Ok(Act::Switch(1)));
    assert_eq!(sw("switch to notepad"), Err(Refused::Ambiguous(2)));
    assert_eq!(sw("switch to plan"), Ok(Act::Switch(5)));
    assert_eq!(sw("switch to chrome"), Err(Refused::NoTarget));
    // A part of a word in a title is no match.
    assert_eq!(sw("switch to note"), Err(Refused::NoTarget));
}

#[test]
fn norm_and_loose() {
    assert_eq!(norm("  Re&ply\u{2026} "), "reply");
    assert_eq!(norm("File name:"), "file name");
    assert_eq!(norm("Don't Save"), "dont save");
    assert_eq!(norm("Ændr   Øl"), "ændr øl");
    assert_eq!(loose("Inbox (3)"), Some("inbox".into()));
    assert_eq!(loose("Reply (Ctrl+R)"), Some("reply".into()));
    assert_eq!(loose("Inbox 12 unread"), Some("inbox".into()));
    assert_eq!(loose("Indbakke 4 ulæste"), Some("indbakke".into()));
    assert_eq!(loose("Inbox"), None);
    assert_eq!(loose("(3)"), None);
    assert_eq!(loose("Page 2"), None);
}

#[test]
fn the_talker_is_told_what_was_done() {
    let els = outlook();
    let a = act("click reply", &els).unwrap();
    assert_eq!(
        told(&a, &els, &[], "Outlook"),
        "done by reflex: clicked Reply in Outlook"
    );
    let a = act("open budget.xlsx", &[el("budget.xlsx", "ListItem")]).unwrap();
    assert_eq!(
        told(&a, &[el("budget.xlsx", "ListItem")], &[], "Explorer"),
        "done by reflex: opened budget.xlsx in Explorer"
    );
    assert_eq!(
        told(&Act::Scroll(Dir::Down), &[], &[], ""),
        "done by reflex: scrolled down"
    );
    assert_eq!(
        told(&Act::Type("Hej".into()), &[], &[], "Outlook"),
        "done by reflex: typed \"Hej\" into the focused field in Outlook"
    );
}
