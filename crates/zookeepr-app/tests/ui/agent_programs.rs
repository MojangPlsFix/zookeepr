//! `zookeepr program …` through a real core: an agent changes the user's own programs, who reads each change.

use serde_json::json;

use crate::app_asks::Agent;

/// AC-CLI-70: what an agent adds stands in the menu and has not run; the user reads each change with its command, an answer
/// has none, and the shortcut is the user's.
#[test]
fn an_agent_changes_the_users_own_programs() {
    let text = "# mine\n[[programs]]\nname = \"git\" # the best\ncommand = \"lazygit --token s3cret\"\n\n\
                [keys]\n\"program.git\" = \"Ctrl+Shift+6\"\n";
    let mut agent = Agent::start(text);
    let menu = |agent: &mut Agent| {
        let programs = agent.app.driver.cx.update(|cx| {
            let config = cx.global::<zookeepr_app::ui::window::AppConfig>().config();
            config
                .programs
                .iter()
                .map(|p| format!("{}: {}", p.name, p.line()))
                .collect::<Vec<_>>()
        });
        programs.join(", ")
    };
    let told = |agent: &mut Agent, words: &str| {
        let text = agent.app.driver.text_dump();
        assert!(
            text.has(&format!("The terminal “planner” {words}")),
            "{words}: {text:?}"
        );
        agent.app.driver.click("term.notice.action:Dismiss");
    };

    assert_eq!(agent.ok("program list"), json!([{"name": "git"}]));
    let dev = agent.ok("program add Dev -- npm run dev --open");
    assert_eq!(dev, json!({"name": "Dev"}));
    assert_eq!(menu(&mut agent), "git: lazygit --token s3cret, Dev: npm run dev --open");
    told(&mut agent, "added the program “Dev”. It runs “npm run dev --open”.");
    assert_eq!(agent.app.read(|r, _| r.terminals().len()), 1, "nothing was started");

    agent.ok("program edit git --name Git -- tig --all");
    assert_eq!(menu(&mut agent), "Git: tig --all, Dev: npm run dev --open");
    told(&mut agent, "renamed the program “git” to “Git”.");
    told(
        &mut agent,
        "changed the program “Git” from “lazygit --token s3cret” to “tig --all”.",
    );
    let now = agent.file.text();
    let ours = text.replace("\"git\"", "\"Git\"").replace("program.git", "program.Git");
    let ours = ours.replace("lazygit --token s3cret", "tig --all");
    let added = "[[programs]]\nname = \"Dev\"\ncommand = \"npm run dev --open\"\n";
    assert_eq!(now, ours.replace("\n[keys]", &format!("\n{added}\n[keys]")));
    agent.ok("program edit Git --name Git -- tig --all");
    assert_eq!(agent.notice(), None, "nothing changed");

    let looked = agent.ok("program edit Git --icon md-git --color teal");
    assert_eq!(looked, json!({"name": "Git", "icon": "md-git", "color": "teal"}));
    told(&mut agent, "changed the icon or colour of the program “Git”.");
    let list = agent.ok("program list");
    assert_eq!(
        list,
        json!([{"name": "Git", "icon": "md-git", "color": "teal"}, {"name": "Dev"}])
    );
    agent.ok("program edit Git -- tig --all");
    assert_eq!(agent.ok("program list"), list, "the rest of it stays");
    for line in ["program edit Git --icon nope!", "program add x --color nope -- x"] {
        assert_eq!(agent.refused(line).0, "invalid_name", "{line}");
    }
    agent.ok("program edit Git --icon none --color none");
    assert_eq!(agent.file.text(), now);
    agent.app.driver.click("term.notice.action:Dismiss");

    for (line, why) in [
        ("program add Dev -- x", "There is a program called Dev already"),
        ("program edit Dev --name Git", "There is a program called Git already"),
        ("program edit gone -- x", "there are: Git, Dev"),
        ("program remove gone", "there are: Git, Dev"),
        ("config set keys.program.Git Ctrl+Shift+7", "is the user's to change"),
        ("config set programs x", "zookeepr program list"),
    ] {
        let (_, said) = agent.refused(line);
        assert!(said.contains(why) && !said.contains("tig"), "{line}: {said}");
    }
    assert_eq!(agent.file.text(), now);

    assert_eq!(agent.ok("program remove Git"), json!({"removed": "Git"}));
    told(&mut agent, "removed the program “Git”. It ran “tig --all”.");
    assert_eq!(agent.file.text(), format!("# mine\n\n{added}\n[keys]\n"));
    assert_eq!(agent.ok("program list"), json!([{"name": "Dev"}]));
}
