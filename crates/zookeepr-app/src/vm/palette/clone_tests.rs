//! The add step for an address, and the step for its folder.

use super::*;
use crate::vm::keymap::PaletteKey;

const ZOO: &str = "https://github.com/ada/zoo";

fn plan(shown: &str, exists: bool) -> Answer {
    Ok(Planned {
        address: format!("{ZOO}.git"),
        name: "zoo".to_owned(),
        path: shown.replace('~', "/home/ada"),
        shown: shown.to_owned(),
        exists,
    })
}

fn typed(text: &str) -> Palette {
    let mut p = Palette::text(Step::AddProject, "");
    p.complete("", &["src".into()]);
    p.set_query(text);
    p
}

/// The folder step of [`ZOO`], home's folders listed.
fn folder_step() -> Palette {
    let mut p = typed(ZOO);
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Fill(String::new()));
    p.complete("", &["projects".into(), "work".into()]);
    p
}

fn answer(p: &mut Palette, answer: Answer) -> Option<Outcome> {
    let question = p.clone_question().expect("a question");
    p.answer_clone(&question, answer)
}

fn titles(p: &Palette) -> Vec<String> {
    let title = |at: usize| p.items()[at].title.to_string();
    p.results().iter().map(|r| title(r.index)).collect()
}

fn selected(p: &Palette) -> Option<&str> {
    p.selected().map(|item| item.title.as_ref())
}

fn clone_to(folder: &str, path: &str) -> Outcome {
    Outcome::Clone(Cloning::Clone {
        address: format!("{ZOO}.git"),
        name: "zoo".into(),
        folder: folder.into(),
        path: path.into(),
    })
}

#[test]
fn an_address_goes_on_to_an_empty_folder_step() {
    let mut p = typed(ZOO);
    assert_eq!(p.completion_prefix(), None, "an address is no folder");
    assert_eq!(p.clone_question(), None, "no folder is thought of yet");
    assert_eq!(titles(&p), ["Clone zoo…"]);
    assert_eq!(selected(&p), Some("Clone zoo…"));
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Fill(String::new()));

    assert_eq!(p.mode().path().as_deref(), Some("Clone zoo to ›"));
    assert_eq!((p.query(), p.completion_prefix()), ("", Some("")));
    p.complete("", &["projects".into(), "work".into()]);
    assert_eq!(titles(&p), ["projects", "work"], "the folders alone");
    assert_eq!((selected(&p), p.clone_question()), (None, None));
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay, "nothing is chosen");
    assert_eq!(p.error(), None);
}

#[test]
fn a_typed_folder_is_taken_with_one_enter() {
    let mut p = folder_step();
    p.set_query("~/projects");
    let question = ClonePlan {
        address: ZOO.into(),
        path: "~/projects".into(),
    };
    assert_eq!(p.clone_question(), Some(question));
    assert_eq!(titles(&p), ["Clone zoo"], "no folder before the core said which");
    p.complete("~/projects", &["~/projects".into()]);
    assert_eq!(
        answer(&mut p, plan("~/projects/zoo", false)),
        None,
        "nobody pressed Enter"
    );
    assert_eq!(titles(&p), ["Clone to ~/projects/zoo", "~/projects"]);
    assert_eq!(selected(&p), Some("Clone to ~/projects/zoo"));
    let done = clone_to("~/projects", "/home/ada/projects/zoo");
    assert_eq!(p.handle(PaletteKey::Enter), done);

    // As fast as he types: the Enter waits for the answer.
    let mut p = folder_step();
    p.set_query("~/projects");
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
    assert_eq!(p.items()[0].end.as_deref(), Some(PENDING));
    assert_eq!(answer(&mut p, plan("~/projects/zoo", false)), Some(done));
}

#[test]
fn a_listed_folder_is_gone_into_as_in_the_add_step() {
    let mut p = folder_step();
    p.handle(PaletteKey::Down);
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Fill("projects/".into()));
    p.set_query("projects/");
    p.complete("projects/", &["projects/app".into()]);
    answer(&mut p, plan("~/projects/zoo", false));
    assert_eq!(titles(&p), ["Clone to ~/projects/zoo", "projects/app"]);
    p.handle(PaletteKey::Down);
    answer(&mut p, plan("~/projects/zoo-2", false));
    assert_eq!(selected(&p), Some("projects/app"), "an answer moves nothing");
    p.handle(PaletteKey::Up);
    let done = clone_to("projects/", "/home/ada/projects/zoo-2");
    assert_eq!(p.handle(PaletteKey::Enter), done);
}

#[test]
fn a_checkout_that_is_there_is_added() {
    let mut p = folder_step();
    p.set_query("~");
    answer(&mut p, plan("~/zoo", true));
    assert_eq!(titles(&p), ["Add ~/zoo"]);
    let add = Cloning::Add {
        path: "/home/ada/zoo".into(),
    };
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Clone(add));
}

#[test]
fn an_answer_to_an_older_text_is_dropped() {
    let mut p = folder_step();
    p.set_query("~/pro");
    let before = p.clone_question().expect("a question");
    p.handle(PaletteKey::Enter);
    p.set_query("~/projects");
    assert_eq!(p.answer_clone(&before, plan("~/pro", false)), None);
    assert_eq!(titles(&p), ["Clone zoo"]);
    let now = answer(&mut p, plan("~/projects/zoo", false));
    assert_eq!(now, None, "another text is another choice");
}

#[test]
fn escape_goes_back_to_the_address() {
    let mut p = folder_step();
    assert!(p.is_emptied());
    p.set_query("~/projects");
    assert!(!p.is_emptied());
    assert_eq!(p.handle(PaletteKey::Escape), Outcome::Fill(ZOO.into()));
    assert_eq!((p.mode(), p.query()), (&Mode::Text(Step::AddProject), ZOO));
    assert_eq!(titles(&p), ["Clone zoo…"]);
    assert!(!p.is_emptied());
    assert_eq!(p.handle(PaletteKey::Escape), Outcome::Close);
}

#[test]
fn a_folder_that_cannot_be_taken_says_why_on_enter() {
    let mut p = folder_step();
    p.set_query("rel");
    p.complete("rel", &["release".into()]);
    answer(&mut p, Err("not there".into()));
    assert_eq!(p.error(), None, "it is still typed");
    assert_eq!(selected(&p), None, "Enter does not take a completion nobody chose");
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
    assert_eq!(p.error(), Some("not there"));

    p.set_query("rele");
    p.handle(PaletteKey::Enter);
    assert_eq!(answer(&mut p, Err("nor there".into())), None);
    assert_eq!(p.error(), Some("nor there"), "he pressed Enter already");
}

#[test]
fn what_cannot_be_cloned_is_refused_here() {
    let mut p = typed("https://ada:hunter2@github.com/ada/zoo");
    assert!(titles(&p).is_empty(), "the secret stays in the field");
    assert_eq!(p.error(), Some(Refusal::Secret.message()));
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
    assert_eq!(p.error(), Some(Refusal::Secret.message()));
    // On the way to an address.
    p.set_query("https://github.com/ada");
    assert_eq!((p.error(), titles(&p).len()), (None, 0));
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
    assert_eq!(p.error(), Some(Refusal::NoRepository.message()));
}

#[test]
fn an_older_core_says_what_helps_and_takes_folders_as_before() {
    let mut p = Palette::text(Step::AddProject, "");
    p.cannot_clone("Restart it.".into());
    p.set_query(ZOO);
    assert_eq!(titles(&p), [CANNOT]);
    assert_eq!(p.items()[0].second.as_ref().expect("help").text, "Restart it.");
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
    assert_eq!(p.mode(), &Mode::Text(Step::AddProject));
    p.set_query("/src/zoo");
    p.complete("/src/zoo", &["/src/zoo".into()]);
    assert_eq!(titles(&p), ["/src/zoo"], "a folder has its completions again");
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Submit("/src/zoo".into()));
}

#[test]
fn a_clone_that_failed_opens_its_step_with_what_was_entered() {
    let p = Palette::text(Step::AddProject, ZOO);
    assert_eq!(selected(&p), Some("Clone zoo…"));
    let p = Palette::clone_to(ZOO, "zoo", "~/full").refused("no space");
    assert_eq!((p.query(), p.error()), ("~/full", Some("no space")));
    assert_eq!(selected(&p), Some("Clone zoo"));
}
