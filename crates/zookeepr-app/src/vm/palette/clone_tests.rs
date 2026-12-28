//! The add step's rows for an address.

use super::*;
use crate::vm::keymap::PaletteKey;

const ZOO: &str = "https://github.com/ada/zoo";

fn plan(shown: &str, exists: bool) -> Answer {
    Answer::Planned(Planned {
        address: ZOO.to_owned(),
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

fn clone_to(path: &str) -> Outcome {
    Outcome::Clone(Cloning::Clone {
        address: ZOO.into(),
        name: "zoo".into(),
        path: path.into(),
    })
}

#[test]
fn one_enter_clones_an_address() {
    let mut p = typed(ZOO);
    assert_eq!(p.completion_prefix(), None, "an address is no folder");
    let question = ClonePlan {
        address: ZOO.into(),
        path: None,
    };
    assert_eq!(p.clone_question(), Some(question));
    assert_eq!(titles(&p), ["Clone zoo", TO_ANOTHER]);
    assert_eq!(
        answer(&mut p, plan("~/projects/zoo", false)),
        None,
        "nobody pressed Enter"
    );
    assert_eq!(titles(&p), ["Clone to ~/projects/zoo", TO_ANOTHER]);
    assert_eq!(selected(&p), Some("Clone to ~/projects/zoo"));
    assert_eq!(p.handle(PaletteKey::Enter), clone_to("/home/ada/projects/zoo"));
}

#[test]
fn a_checkout_that_is_there_is_added() {
    let mut p = typed(ZOO);
    answer(&mut p, plan("~/zoo", true));
    assert_eq!(titles(&p), ["Add ~/zoo", TO_ANOTHER]);
    let add = Cloning::Add {
        path: "/home/ada/zoo".into(),
    };
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Clone(add));
}

#[test]
fn an_enter_before_the_answer_waits_for_it() {
    let mut p = typed(ZOO);
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
    assert_eq!(p.items()[0].end.as_deref(), Some(PENDING));
    assert_eq!(answer(&mut p, plan("~/zoo", false)), Some(clone_to("/home/ada/zoo")));

    let mut p = typed(ZOO);
    p.handle(PaletteKey::Down);
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
    assert_eq!(selected(&p), Some(TO_ANOTHER));
    assert_eq!(
        answer(&mut p, plan("~/zoo", false)),
        Some(Outcome::Fill("~/zoo".into()))
    );

    let mut p = typed(ZOO);
    p.handle(PaletteKey::Enter);
    p.set_query("https://github.com/ada/zoology");
    assert_eq!(
        answer(&mut p, plan("~/zoology", false)),
        None,
        "another text is another choice"
    );
}

#[test]
fn an_answer_to_an_older_text_is_dropped() {
    let mut p = typed("https://github.com/ada/zo");
    let before = p.clone_question().expect("a question");
    p.set_query(ZOO);
    assert_eq!(p.answer_clone(&before, plan("~/zo", false)), None);
    assert_eq!(titles(&p)[0], "Clone zoo");
    p.set_query("/src/z");
    assert_eq!(p.answer_clone(&before, plan("~/zo", false)), None);
    assert!(titles(&p).is_empty(), "a folder has its completions again");
    p.complete("/src/z", &["/src/zoo".into()]);
    assert_eq!(titles(&p), ["/src/zoo"]);
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Submit("/src/z".into()));
}

#[test]
fn another_folder_is_typed_with_completions() {
    let mut p = typed(ZOO);
    answer(&mut p, plan("~/projects/zoo", false));
    p.handle(PaletteKey::Down);
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Fill("~/projects/zoo".into()));
    assert_eq!(p.mode().path().as_deref(), Some("Add project › zoo ›"));
    assert_eq!(p.query(), "~/projects/zoo");
    assert_eq!(selected(&p), Some("Clone to ~/projects/zoo"), "Enter again takes it");

    p.set_query("~/w");
    assert_eq!(p.completion_prefix(), Some("~/w"));
    assert_eq!(p.clone_question().expect("asked").path.as_deref(), Some("~/w"));
    p.complete("~/w", &["~/work".into()]);
    assert_eq!(titles(&p), ["Clone to ~/w", "~/work"]);
    p.handle(PaletteKey::Down);
    answer(&mut p, plan("~/w-2", false));
    assert_eq!(titles(&p), ["Clone to ~/w-2", "~/work"]);
    assert_eq!(selected(&p), Some("~/work"), "the answer moves nothing");
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Fill("~/work/".into()));
    p.set_query("~/work/");
    answer(&mut p, plan("~/work/zoo", false));
    assert_eq!(p.handle(PaletteKey::Enter), clone_to("/home/ada/work/zoo"));
}

#[test]
fn a_folder_that_cannot_be_taken_says_why_on_enter() {
    let mut p = typed(ZOO);
    answer(&mut p, plan("~/zoo", false));
    p.handle(PaletteKey::Down);
    p.handle(PaletteKey::Enter);
    p.set_query("rel");
    p.complete("rel", &["release".into()]);
    answer(&mut p, Answer::Failed("not there".into()));
    assert_eq!(p.error(), None, "it is still typed");
    assert_eq!(selected(&p), None, "Enter does not take a completion nobody chose");
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
    assert_eq!(p.error(), Some("not there"));
    p.set_query("  ");
    assert_eq!(p.clone_question(), None);
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
}

#[test]
fn what_cannot_be_cloned_is_refused_here() {
    let mut p = typed("https://ada:hunter2@github.com/ada/zoo");
    assert_eq!(p.clone_question(), None, "the secret stays in the field");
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
fn a_failed_question_shows_at_once() {
    let mut p = typed(ZOO);
    answer(&mut p, Answer::Failed("not connected".into()));
    assert_eq!((p.error(), titles(&p).len()), (Some("not connected"), 0));
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
    assert_eq!(p.error(), Some("not connected"));
}

#[test]
fn an_older_core_says_what_helps_and_takes_folders_as_before() {
    let mut p = typed(ZOO);
    answer(&mut p, Answer::Older("Restart it.".into()));
    assert_eq!(titles(&p), [CANNOT]);
    assert_eq!(p.items()[0].second.as_ref().expect("help").text, "Restart it.");
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Stay);
    p.set_query("/src/zoo");
    assert_eq!(p.handle(PaletteKey::Enter), Outcome::Submit("/src/zoo".into()));
}

#[test]
fn a_failed_clone_opens_the_step_with_its_address() {
    let p = Palette::text(Step::AddProject, ZOO);
    assert_eq!(titles(&p), ["Clone zoo", TO_ANOTHER]);
    assert_eq!(selected(&p), Some("Clone zoo"));
}
