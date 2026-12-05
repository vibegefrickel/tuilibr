//! The parser and the Tab completion of the command line.

use super::super::{
    CommandError, CommandSpec, ParsedCommand, command_candidates, complete_command, parse_command,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cmd {
    Delete,
    Help,
    Rename,
    Reload,
}

const TABLE: [CommandSpec<'static, Cmd>; 4] = [
    CommandSpec {
        name: "delete",
        about: "delete the item",
        asks: true,
        takes_args: false,
        command: Cmd::Delete,
    },
    CommandSpec {
        name: "help",
        about: "show the commands",
        asks: false,
        takes_args: false,
        command: Cmd::Help,
    },
    CommandSpec {
        name: "rename",
        about: "rename the item",
        asks: false,
        takes_args: true,
        command: Cmd::Rename,
    },
    CommandSpec {
        name: "reload",
        about: "load again",
        asks: false,
        takes_args: false,
        command: Cmd::Reload,
    },
];

fn parsed(command: Cmd, bang: bool, args: &str) -> ParsedCommand<'_, Cmd> {
    ParsedCommand {
        command,
        bang,
        args,
    }
}

#[test]
fn a_line_gives_its_command_its_bang_and_its_arguments() {
    assert_eq!(parse_command(&TABLE, "  "), Ok(None));
    assert_eq!(
        parse_command(&TABLE, " delete "),
        Ok(Some(parsed(Cmd::Delete, false, "")))
    );
    assert_eq!(
        parse_command(&TABLE, "delete!"),
        Ok(Some(parsed(Cmd::Delete, true, "")))
    );
    assert_eq!(
        parse_command(&TABLE, "rename  my  trip "),
        Ok(Some(parsed(Cmd::Rename, false, "my  trip")))
    );
}

#[test]
fn an_unknown_name_stray_arguments_and_a_stray_bang_are_errors_with_their_text() {
    let unknown = parse_command(&TABLE, "frob").expect_err("frob is unknown");
    assert_eq!(unknown.to_string(), "unknown command: frob");
    assert_eq!(
        parse_command(&TABLE, "delete all"),
        Err(CommandError::Unknown("delete all".to_owned()))
    );
    let bang = parse_command(&TABLE, "help!").expect_err("help asks nothing");
    assert_eq!(bang.to_string(), "no ! for :help");
}

#[test]
fn tab_completes_as_far_as_the_names_agree() {
    assert_eq!(complete_command(&TABLE, "d"), ("delete".to_owned(), vec![]));
    assert_eq!(
        complete_command(&TABLE, "r"),
        ("re".to_owned(), vec!["rename", "reload"])
    );
    assert_eq!(complete_command(&TABLE, "x"), ("x".to_owned(), vec![]));
    assert_eq!(
        complete_command(&TABLE, "rename a"),
        ("rename a".to_owned(), vec![])
    );
    assert_eq!(
        complete_command(&TABLE, ""),
        (String::new(), vec!["delete", "help", "rename", "reload"])
    );
}

#[test]
fn the_candidates_list_every_match_and_none_past_the_name() {
    assert_eq!(command_candidates(&TABLE, "de"), ["delete"]);
    assert_eq!(command_candidates(&TABLE, "re"), ["rename", "reload"]);
    assert!(command_candidates(&TABLE, "delete!").is_empty());
    assert!(command_candidates(&TABLE, "rename a").is_empty());
}
