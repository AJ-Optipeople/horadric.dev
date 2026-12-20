//! The Account menu's Local LLM: where the server is, kept in the state
//! folder with its token in Credential Manager, the steps that set it up,
//! and what a new Claude Code session gets from it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use horadric_core::local_llm::{self, Found, LocalLlm, Model, Preset};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

use crate::ask;
use crate::credential;
use crate::dialog::{self, Dialog, Tone};
use crate::toast::Kind;

/// What is kept, read once: every session start asks, and the file only
/// changes through [`save`].
static KEPT: Mutex<Option<LocalLlm>> = Mutex::new(None);

thread_local! {
    /// The token step's text when it was clicked away from, most likely to
    /// copy the token from another window. Going through the steps again
    /// finds it filled in. In memory only, like the field itself.
    static TOKEN_DRAFT: RefCell<Option<ask::Draft>> = const { RefCell::new(None) };
}

/// How long the server may take over each step of the test. One on this
/// PC or the local network answers in milliseconds; one that is off does
/// not answer at all, and the human is waiting.
const PATIENCE_MS: i32 = 4000;

/// The Credential Manager name of the server's token, the state folder's
/// name first, so a dev instance keeps its own, as the backup's secrets do.
fn target() -> String {
    format!("{} local LLM token", horadric_hooks::state_name())
}

/// The setting as kept, off when there is none.
pub(crate) fn current() -> LocalLlm {
    let Ok(mut kept) = KEPT.lock() else {
        return LocalLlm::default();
    };
    kept.get_or_insert_with(|| {
        horadric_hooks::state_dir()
            .and_then(|d| std::fs::read_to_string(d.join(local_llm::FILE)).ok())
            .map(|t| local_llm::parse(&t))
            .unwrap_or_default()
    })
    .clone()
}

fn save(l: &LocalLlm) -> Result<(), String> {
    let dir = horadric_hooks::state_dir().ok_or("no state folder")?;
    std::fs::write(dir.join(local_llm::FILE), local_llm::to_text(l))
        .map_err(|e| format!("cannot keep the setting: {e}"))?;
    if let Ok(mut kept) = KEPT.lock() {
        *kept = Some(l.clone());
    }
    Ok(())
}

fn token() -> Option<String> {
    credential::read(&target()).and_then(|(_, s)| String::from_utf8(s).ok())
}

fn keep_token(token: &str) -> Result<(), String> {
    if token.trim().is_empty() {
        credential::delete(&target());
        return Ok(());
    }
    credential::write(&target(), "token", token.trim().as_bytes())
}

/// The model in use, for the Account row, when sessions start on it.
pub(crate) fn active_model() -> Option<String> {
    let l = current();
    l.active().then_some(l.model)
}

/// What a new Claude Code session adds to its environment: nothing
/// unless the local model is on.
pub(crate) fn session_env() -> Vec<(String, String)> {
    let l = current();
    if !l.active() {
        return Vec::new();
    }
    l.env(token().as_deref())
}

/// Turns the kept server on or off, keeping it either way.
pub(super) fn set_enabled(on: bool) -> Result<(), String> {
    let mut l = current();
    l.enabled = on;
    save(&l)
}

/// Asks the server at `url` for its models, then whether it has the
/// Messages API. Nothing more is asked once the server cannot be reached,
/// so a wrong address costs one wait, not three.
fn probe(url: &str, token: &str) -> Result<Found, String> {
    let bearer = format!("Bearer {}", token.trim());
    let mut headers: Vec<(&str, &str)> = Vec::new();
    if !token.trim().is_empty() {
        headers.push(("Authorization", bearer.as_str()));
        headers.push(("x-api-key", token.trim()));
    }
    let ask = |method: &str, path: &str, extra: &[(&str, &str)], body: &[u8]| {
        let all: Vec<(&str, &str)> = headers.iter().chain(extra).copied().collect();
        crate::net::request_within(
            method,
            &format!("{url}{path}"),
            &all,
            body,
            4 << 20,
            PATIENCE_MS,
        )
        .map(|a| (a.status, a.body))
    };
    let mut lists = Vec::new();
    for path in local_llm::MODEL_PATHS {
        let reply = ask("GET", path, &[], &[]);
        let unreachable = reply.is_err();
        let listed = matches!(&reply, Ok((200, b)) if local_llm::parse_models(b).is_some());
        lists.push(reply);
        if unreachable {
            return local_llm::verdict(url, &lists, None);
        }
        if listed {
            break;
        }
    }
    let messages = ask(
        "POST",
        local_llm::MESSAGES_PATH,
        &[
            ("Content-Type", "application/json"),
            ("anthropic-version", "2023-06-01"),
        ],
        local_llm::MESSAGES_PROBE.as_bytes(),
    );
    let mut found = local_llm::verdict(url, &lists, Some(&messages))?;
    for path in local_llm::CONTEXT_PATHS {
        if let Ok((200, body)) = ask("GET", path, &[], &[]) {
            found.contexts = local_llm::parse_contexts(&body);
        }
        if !found.contexts.is_empty() {
            break;
        }
    }
    Ok(found)
}

/// What the test thread and the dialog waiting on it share: the dialog's
/// window once it shows, and the answer once it is in. Whichever comes
/// second closes the dialog, so a fast answer is never missed.
#[derive(Default)]
struct Waiting {
    hwnd: Option<isize>,
    answer: Option<Result<Found, String>>,
}

fn close(hwnd: isize) {
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// Tests the server off the UI thread while a dialog says so. None when
/// the human cancelled.
fn test(url: &str, token: &str) -> Option<Result<Found, String>> {
    let shared = Arc::new(Mutex::new(Waiting::default()));
    {
        let shared = Arc::clone(&shared);
        let (url, token) = (url.to_string(), token.to_string());
        std::thread::spawn(move || {
            let answer = probe(&url, &token);
            if let Ok(mut w) = shared.lock() {
                w.answer = Some(answer);
                if let Some(h) = w.hwnd {
                    close(h);
                }
            }
        });
    }
    let text = format!(
        "Asking {} for its models and whether it speaks Claude Code's API. \
         This takes a few seconds at most.",
        local_llm::host_of(url)
    );
    let app = super::with_app(|app| Rc::clone(&app.shared))?;
    let opened = |hwnd: HWND| {
        if let Ok(mut w) = shared.lock() {
            w.hwnd = Some(hwnd.0 as isize);
            if w.answer.is_some() {
                close(hwnd.0 as isize);
            }
        }
    };
    let pressed = dialog::show_opened(
        &app.gpu,
        &app.metrics,
        &Dialog {
            tone: Tone::Question,
            title: "Testing the connection",
            text: &text,
            buttons: &["Cancel"],
            default: 0,
            check: None,
        },
        &opened,
    );
    let answer = shared.lock().ok()?.answer.take();
    match pressed {
        Some(_) => None,
        None => answer,
    }
}

/// Where the steps are.
enum Step {
    Preset,
    Address,
    Token,
    Test,
    Model,
    Context,
    Confirm,
}

const ABOUT: &str = "Claude Code can run on a model served on this PC or your network \
     instead of Anthropic's Claude. Pick the server: LM Studio on this PC, Ollama \
     here or on another PC, or another server that speaks Anthropic's API.\n\n\
     Give the model a moderate context of 64k to 128k tokens: less and Claude Code \
     fails without saying why, while a huge one overflows the GPU's memory and \
     slows the whole PC. Set it in LM Studio when loading the model, for Ollama \
     with OLLAMA_CONTEXT_LENGTH=65536 on the server. Web search and prompt caching only \
     work on Claude.";

/// Asks for the token, keeping what was typed when the input is clicked
/// away from rather than answered or cancelled.
fn ask_token(question: &ask::Ask) -> Option<ask::Answer> {
    let shared = super::with_app(|app| Rc::clone(&app.shared))?;
    let kept = TOKEN_DRAFT.with(|d| d.borrow_mut().take());
    let reply = ask::ask_or_leave(shared, None, question, "", kept.as_ref());
    match reply {
        ask::Reply::Answered(a) => Some(a),
        ask::Reply::Left(d) => {
            if d.text != question.initial {
                TOKEN_DRAFT.with(|k| *k.borrow_mut() = Some(d));
            }
            None
        }
        ask::Reply::Cancelled => None,
    }
}

/// The context question's prompt, with what the server said about
/// `model` if it did.
fn context_prompt(model: &str, reported: Option<u64>) -> String {
    let said = match reported {
        Some(n) if n < 64_000 => format!(
            "The server runs {model} with {n} tokens, too few for Claude Code: \
             give it 64k to 128k on the server, then put that here. "
        ),
        Some(n) => format!("The server runs {model} with {n} tokens. "),
        None => format!(
            "The server does not say what {model} runs with until it is loaded: \
             LM Studio shows it when loading the model, Ollama in ollama ps. "
        ),
    };
    format!(
        "{said}Sessions compact before they reach it. Leave it empty if you \
         do not know, and Claude Code assumes 200k."
    )
}

/// The address question's prompt for `preset`.
fn address_prompt(preset: Preset) -> &'static str {
    match preset {
        Preset::LmStudio => {
            "LM Studio's server address. Start the server in LM Studio's Developer \
             tab; its port is shown there."
        }
        Preset::Ollama => {
            "Ollama's address: localhost on this PC, or the PC that runs it, such as \
             192.168.1.20. Port 11434 is assumed."
        }
        Preset::Custom => {
            "The server's address, such as http://gpu-box:8000. It must answer \
             Anthropic's Messages API at /v1/messages."
        }
    }
}

/// Walks the human through setting up a local model: the kind of server,
/// its address, a token if it wants one, a test that lists its models,
/// the pick of one, and what to know before using it. Saves and turns it
/// on at the end; anywhere before, Esc leaves things as they were.
pub(super) fn setup() {
    let saved = current();
    let mut preset = Preset::of(&saved.url);
    let mut typed = String::new();
    let mut url = saved.url.clone();
    let mut secret = token().unwrap_or_default();
    let mut found: Option<Found> = None;
    let mut model = saved.model.clone();
    let mut context = saved.context;
    let mut step = Step::Preset;
    loop {
        step = match step {
            Step::Preset => {
                let buttons: Vec<&str> = Preset::ALL
                    .iter()
                    .map(|p| p.button())
                    .chain(["Cancel"])
                    .collect();
                let pressed = super::ask(&Dialog {
                    tone: Tone::Question,
                    title: "Local LLM",
                    text: ABOUT,
                    buttons: &buttons,
                    default: Preset::ALL.iter().position(|p| *p == preset).unwrap_or(0),
                    check: None,
                });
                let Some(&picked) = pressed.and_then(|i| Preset::ALL.get(i)) else {
                    return;
                };
                typed = match (picked == Preset::of(&saved.url), saved.url.is_empty()) {
                    (true, false) => local_llm::host_of(&saved.url).to_string(),
                    _ => picked.address().to_string(),
                };
                preset = picked;
                Step::Address
            }
            Step::Address => {
                let Some(a) = super::ask_beside(
                    None,
                    &ask::Ask {
                        title: "Local LLM: server",
                        prompt: address_prompt(preset),
                        initial: &typed,
                        placeholder: "192.168.1.20",
                        verb: "go on",
                        notes: false,
                        secret: false,
                        pick: None,
                    },
                ) else {
                    return;
                };
                typed = a.text.trim().to_string();
                match local_llm::normalize(&typed, preset.port()) {
                    Ok(u) => {
                        url = u;
                        Step::Token
                    }
                    Err(why) => {
                        if !retry("Not a server address", &why, "Change it") {
                            return;
                        }
                        Step::Address
                    }
                }
            }
            Step::Token => {
                let Some(a) = ask_token(&ask::Ask {
                    title: "Local LLM: token",
                    prompt: "Only if the server asks for one. Leave it empty for \
                                 LM Studio and Ollama as they come. It is kept in \
                                 Windows Credential Manager.",
                    initial: &secret,
                    placeholder: "none",
                    verb: "test the connection",
                    notes: false,
                    secret: true,
                    pick: None,
                }) else {
                    return;
                };
                secret = a.text.trim().to_string();
                Step::Test
            }
            Step::Test => match test(&url, &secret) {
                None => return,
                Some(Ok(f)) => {
                    found = Some(f);
                    Step::Model
                }
                Some(Err(why)) => {
                    let pressed = super::ask(&Dialog {
                        tone: Tone::Error,
                        title: "Cannot use that server",
                        text: &why,
                        buttons: &["Test again", "Change address", "Cancel"],
                        default: 0,
                        check: None,
                    });
                    match pressed {
                        Some(0) => Step::Test,
                        Some(1) => Step::Address,
                        _ => return,
                    }
                }
            },
            Step::Model => {
                let Some(f) = &found else {
                    return;
                };
                let models = ordered(&f.models, &model);
                let Some(picked) = pick_model(&url, f, &models) else {
                    return;
                };
                if picked != model {
                    context = None;
                }
                model = picked;
                Step::Context
            }
            Step::Context => {
                let reported = found.as_ref().and_then(|f| f.context_of(&model));
                let Some(a) = super::ask_beside(
                    None,
                    &ask::Ask {
                        title: "Local LLM: context length",
                        prompt: &context_prompt(&model, reported),
                        initial: &reported
                            .or(context)
                            .map(|n| n.to_string())
                            .unwrap_or_default(),
                        placeholder: "131072",
                        verb: "go on",
                        notes: false,
                        secret: false,
                        pick: None,
                    },
                ) else {
                    return;
                };
                match local_llm::parse_context(&a.text) {
                    Ok(n) => {
                        context = n;
                        Step::Confirm
                    }
                    Err(why) => {
                        if !retry("Not a context length", &why, "Change it") {
                            return;
                        }
                        Step::Context
                    }
                }
            }
            Step::Confirm => {
                let host = local_llm::host_of(&url);
                let warning = found
                    .as_ref()
                    .and_then(|f| local_llm::messages_warning(host, f.messages))
                    .map(|w| format!("{w}\n\n"))
                    .unwrap_or_default();
                let text = format!(
                    "New Claude sessions will run on {model} at {host}. Sessions running \
                     now keep what they started with.\n\n{warning}\
                     Anthropic does not support Claude Code on other models, so expect \
                     rough edges. The Account menu switches back to Claude at any time \
                     and keeps this server for later."
                );
                let pressed = super::ask(&Dialog {
                    tone: match warning.is_empty() {
                        true => Tone::Question,
                        false => Tone::Warning,
                    },
                    title: "Use the local LLM",
                    text: &text,
                    buttons: &["Use it", "Back", "Cancel"],
                    default: 0,
                    check: None,
                });
                match pressed {
                    Some(0) => break,
                    Some(1) => Step::Context,
                    _ => return,
                }
            }
        };
    }
    let l = LocalLlm {
        enabled: true,
        url,
        model,
        context,
    };
    let done = keep_token(&secret).and_then(|()| save(&l));
    super::with_app(|app| {
        match &done {
            Ok(()) => app.toasts.show(
                Kind::Done,
                &format!("Local LLM: {}", l.label()),
                "New Claude sessions start on it.",
            ),
            Err(why) => app
                .toasts
                .show(Kind::Failed, "Cannot keep the local LLM", why),
        }
        if let Some(u) = &app.usage_window {
            u.invalidate();
        }
    });
}

/// The models with the one picked before first, so Enter on the empty
/// field keeps it.
fn ordered(models: &[Model], before: &str) -> Vec<Model> {
    let mut all = models.to_vec();
    if let Some(i) = all.iter().position(|m| m.name == before) {
        let m = all.remove(i);
        all.insert(0, m);
    }
    all
}

/// Asks which model sessions use, offering the server's and taking any
/// name typed, slashes and colons as they are.
fn pick_model(url: &str, found: &Found, models: &[Model]) -> Option<String> {
    let suggest = |text: &str| {
        local_llm::matching(models, text, ask::LIST_ROWS)
            .into_iter()
            .map(|m| ask::Suggestion {
                label: m.name.clone(),
                detail: m.detail.clone(),
                value: m.name.clone(),
            })
            .collect()
    };
    let check = |text: &str| {
        text.trim()
            .is_empty()
            .then(|| "Pick a model or type its name.".to_string())
    };
    let pick = ask::Pick {
        suggest: &suggest,
        check: &check,
        browse: false,
        glyph: crate::theme::SSH_ICON,
        paths: false,
    };
    let count = match models.len() {
        1 => "one model".to_string(),
        n => format!("{n} models"),
    };
    let hidden = match found.hidden {
        0 => String::new(),
        1 => " (an embedding model left out)".to_string(),
        n => format!(" ({n} embedding models left out)"),
    };
    let prompt = format!(
        "{} answered with {count}{hidden}. Pick the one sessions use, or type \
         another name it serves. It needs tool use, and a coding model does best.",
        local_llm::host_of(url)
    );
    let first = models.first().map_or("", |m| m.name.as_str());
    let a = super::ask_beside(
        None,
        &ask::Ask {
            title: "Local LLM: model",
            prompt: &prompt,
            initial: "",
            placeholder: first,
            verb: "use it",
            notes: false,
            secret: false,
            pick: Some(&pick),
        },
    )?;
    Some(a.text.trim().to_string())
}

/// Says what is wrong and asks whether to try again.
fn retry(title: &str, why: &str, again: &str) -> bool {
    super::ask(&Dialog {
        tone: Tone::Error,
        title,
        text: why,
        buttons: &[again, "Cancel"],
        default: 0,
        check: None,
    }) == Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(name: &str) -> Model {
        Model {
            name: name.into(),
            detail: String::new(),
            embedding: false,
        }
    }

    #[test]
    fn the_model_picked_before_comes_first() {
        let all = [model("a"), model("b:1"), model("c/d")];
        let names = |v: Vec<Model>| v.into_iter().map(|m| m.name).collect::<Vec<_>>();
        assert_eq!(names(ordered(&all, "c/d")), ["c/d", "a", "b:1"]);
        assert_eq!(names(ordered(&all, "gone")), ["a", "b:1", "c/d"]);
    }

    #[test]
    fn every_preset_has_its_own_prompt() {
        for p in Preset::ALL {
            assert!(!address_prompt(p).is_empty());
        }
        assert!(address_prompt(Preset::Ollama).contains("11434"));
    }

    #[test]
    fn the_context_prompt_says_what_the_server_runs_and_warns_when_small() {
        let small = context_prompt("qwen3.5:9b", Some(16384));
        assert!(small.contains("16384 tokens, too few"), "{small}");
        let fine = context_prompt("m", Some(131_072));
        assert!(fine.contains("131072 tokens. Sessions"), "{fine}");
        assert!(context_prompt("m", None).contains("ollama ps"));
        for p in [small, fine] {
            assert!(!p.contains("  "), "{p}");
        }
    }
}
