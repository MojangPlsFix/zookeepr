use super::*;

#[test]
fn table_routes_exactly_the_skeleton_methods() {
    assert_eq!(Method::route("core.status"), Some(Method::CoreStatus));
    assert_eq!(Method::route("core.stop"), Some(Method::CoreStop));
    assert_eq!(Method::route("core.restart"), Some(Method::CoreRestart));
    assert_eq!(Method::route("status"), Some(Method::Status));
    assert_eq!(Method::route("events.subscribe"), Some(Method::EventsSubscribe));
    assert_eq!(Method::route("core.settings"), Some(Method::CoreSettings));
    assert_eq!(Method::route("display.set"), Some(Method::DisplaySet));
    assert_eq!(Method::route("app.view"), Some(Method::AppView));
    assert_eq!(Method::route("app.activate"), Some(Method::AppActivate));
    assert_eq!(Method::route("nope.nope"), None);
    assert_eq!(Method::route(""), None);
    let clock = cfg!(feature = "test-hooks").then_some(Method::TestClock);
    assert_eq!(Method::route("test.clock"), clock);
    assert_eq!(Method::route("terminal.new"), Some(Method::TerminalNew));
    assert_eq!(Method::route("terminal.list"), Some(Method::TerminalList));
    assert_eq!(Method::route("terminal.read"), Some(Method::TerminalRead));
    assert_eq!(Method::route("terminal.kill"), Some(Method::TerminalKill));
    assert_eq!(Method::route("terminal.close"), Some(Method::TerminalClose));
    assert_eq!(Method::route("terminal.attach"), Some(Method::TerminalAttach));
    assert_eq!(Method::route("terminal.send"), Some(Method::TerminalSend));
    assert_eq!(Method::route("terminal.send_key"), Some(Method::TerminalSendKey));
    assert_eq!(Method::route("terminal.wait"), Some(Method::TerminalWait));
    assert_eq!(Method::route("terminal.put_file"), Some(Method::TerminalPutFile));
    assert_eq!(Method::route("project.add"), Some(Method::ProjectAdd));
    assert_eq!(Method::route("project.list"), Some(Method::ProjectList));
    assert_eq!(Method::route("project.remove"), Some(Method::ProjectRemove));
    assert_eq!(Method::route("project.update"), Some(Method::ProjectUpdate));
    assert_eq!(Method::route("terminal.update"), Some(Method::TerminalUpdate));
    assert_eq!(Method::route("worktree.list"), Some(Method::WorktreeList));
    assert_eq!(Method::route("worktree.update"), Some(Method::WorktreeUpdate));
    assert_eq!(Method::route("fs.complete"), Some(Method::FsComplete));
    assert_eq!(Method::route("project.rename"), Some(Method::ProjectRename));
    assert_eq!(Method::route("worktree.rename"), Some(Method::WorktreeRename));
    assert_eq!(Method::route("worktree.move"), Some(Method::WorktreeMove));
    assert_eq!(Method::route("worktree.hide"), Some(Method::WorktreeHide));
    assert_eq!(Method::route("group.create"), Some(Method::GroupCreate));
    assert_eq!(Method::route("group.rename"), Some(Method::GroupRename));
    assert_eq!(Method::route("group.remove"), Some(Method::GroupRemove));
    assert_eq!(Method::route("worktree.create"), Some(Method::WorktreeCreate));
    assert_eq!(Method::route("worktree.remove"), Some(Method::WorktreeRemove));
    assert_eq!(Method::route("worktree.branches"), Some(Method::WorktreeBranches));
    assert_eq!(Method::route("op.result"), Some(Method::OpResult));
    assert_eq!(Method::route("worktree.current"), Some(Method::WorktreeCurrent));
    assert_eq!(Method::route("skill.status"), Some(Method::SkillStatus));
    assert_eq!(Method::route("skill.install"), Some(Method::SkillInstall));
    assert_eq!(Method::route("skill.remove"), Some(Method::SkillRemove));
    assert_eq!(Method::route("setup.status"), Some(Method::SetupStatus));
    assert_eq!(Method::route("setup.install"), Some(Method::SetupInstall));
    assert_eq!(Method::route("setup.remove"), Some(Method::SetupRemove));
    assert_eq!(Method::route("setup.answer"), Some(Method::SetupAnswer));
    assert_eq!(Method::route("agent.spawn"), Some(Method::AgentSpawn));
    assert_eq!(Method::route("agent.list"), Some(Method::AgentList));
    assert_eq!(Method::route("agent.send"), Some(Method::AgentSend));
    assert_eq!(Method::route("agent.output"), Some(Method::AgentOutput));
    assert_eq!(Method::route("agent.wait"), Some(Method::AgentWait));
    assert_eq!(Method::route("agent.mark_unread"), Some(Method::AgentMarkUnread));
    assert_eq!(Method::route("notify"), Some(Method::Notify));
    assert_eq!(Method::route("usage.show"), Some(Method::UsageShow));
    assert_eq!(Method::route("usage.refresh"), Some(Method::UsageRefresh));
    assert_eq!(
        Method::route("usage.claude_statusline"),
        Some(Method::UsageClaudeStatusline)
    );
    assert_eq!(Method::route("agent.report_session"), Some(Method::AgentReportSession));
    assert_eq!(Method::route("errors.list"), Some(Method::ErrorsList));
    assert_eq!(Method::route("errors.clear"), Some(Method::ErrorsClear));
    assert_eq!(Method::route("errors.app"), Some(Method::ErrorsApp));
    assert_eq!(Method::route("project.undo_remove"), Some(Method::ProjectUndoRemove));
    assert_eq!(METHODS.len(), 96);
}
