//! Command line parsing for Affe.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

/// The version string: the release tag, `git describe` output or `dev`, set by `build.rs`.
pub const VERSION: &str = env!("AFFE_VERSION");

/// Parsed command line arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cli {
    /// The file to open (optional positional argument).
    pub path: Option<PathBuf>,
    /// `--headless`: bypass the clipboard tool check.
    pub headless: bool,
    /// `--print`: print syntax highlighted text and exit.
    pub print: bool,
    /// `--update`: update to the latest version.
    pub update: bool,
    /// `--exit-after-first-frame` (hidden, not in `--help`): draw the first frame of the editor
    /// to the terminal, then exit with status 0. Used by the startup timing test; see
    /// [`crate::first_frame`] for what the first frame is. Chess and paint ignore it.
    pub exit_after_first_frame: bool,
    /// `-v` / `--version`: display version information and exit.
    pub version: bool,
    /// `-h` / `--help`: display usage information and exit.
    pub help: bool,
}

/// Errors produced while parsing the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    /// An option that Affe does not know, e.g. `--bogus` or `-x`.
    UnknownOption(String),
    /// A flag that takes no value was given one, e.g. `--headless=yes`.
    UnexpectedValue { option: String, value: String },
    /// An option that requires a value was given none.
    MissingValue { option: String },
    /// More than one positional path was given.
    UnexpectedArgument(String),
    /// Any other parser error.
    Other(String),
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownOption(option) => write!(f, "unknown option '{option}'"),
            Self::UnexpectedValue { option, value } => {
                write!(f, "option '{option}' does not take a value (got '{value}')")
            }
            Self::MissingValue { option } => write!(f, "option '{option}' requires a value"),
            Self::UnexpectedArgument(argument) => {
                write!(f, "unexpected extra argument '{argument}'")
            }
            Self::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for CliError {}

/// Parses command line arguments. The iterator must NOT include the program name.
pub fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Cli, CliError> {
    use lexopt::prelude::*;

    let mut cli = Cli::default();
    let mut parser = lexopt::Parser::from_args(args);

    while let Some(arg) = parser.next().map_err(convert_error)? {
        match arg {
            Long("headless") => cli.headless = true,
            Long("print") => cli.print = true,
            Long("update") => cli.update = true,
            Long("exit-after-first-frame") => cli.exit_after_first_frame = true,
            Short('v') | Long("version") => cli.version = true,
            Short('h') | Long("help") => cli.help = true,
            Value(value) => {
                if cli.path.is_some() {
                    return Err(CliError::UnexpectedArgument(
                        value.to_string_lossy().into_owned(),
                    ));
                }
                cli.path = Some(PathBuf::from(value));
            }
            Short(c) => return Err(CliError::UnknownOption(format!("-{c}"))),
            Long(name) => return Err(CliError::UnknownOption(format!("--{name}"))),
        }
    }

    Ok(cli)
}

fn convert_error(error: lexopt::Error) -> CliError {
    use lexopt::Error;

    match error {
        Error::UnexpectedOption(option) => CliError::UnknownOption(option),
        Error::UnexpectedValue { option, value } => CliError::UnexpectedValue {
            option,
            value: value.to_string_lossy().into_owned(),
        },
        Error::MissingValue { option } => CliError::MissingValue {
            option: option.unwrap_or_else(|| "<value>".to_owned()),
        },
        Error::UnexpectedArgument(argument) => {
            CliError::UnexpectedArgument(argument.to_string_lossy().into_owned())
        }
        other => CliError::Other(other.to_string()),
    }
}

/// The text printed when `affe` is started without a file (`check_for_file` of the Python
/// version): the version line and how to pass a file.
pub fn no_file_text() -> String {
    format!(
        "This is affe - a full-fledged editor (version {VERSION}).\n\
         I need a file to open. Run me like this:\n\
         \n\
         \x20 affe <file>\n\
         \n"
    )
}

/// The text printed for `-h` / `--help`.
pub fn help_text() -> String {
    format!(
        "This is affe - a full-fledged editor (version {VERSION}).

Usage: affe [OPTIONS] [path]

Arguments:
  [path]         file path

Options:
      --headless  bypass clipboard check
      --print     print syntax highlighted text and exit
      --update    update to latest version
  -v, --version   display version information and exit
  -h, --help      display this help and exit
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, CliError> {
        parse_args(args.iter().map(OsString::from))
    }

    #[test]
    fn no_flags_gives_defaults() {
        assert_eq!(parse(&[]), Ok(Cli::default()));
    }

    #[test]
    fn path_only() {
        let cli = parse(&["notes.txt"]).unwrap();
        assert_eq!(cli.path, Some(PathBuf::from("notes.txt")));
        assert!(!cli.headless && !cli.print && !cli.update && !cli.version && !cli.help);
    }

    #[test]
    fn headless_flag() {
        let cli = parse(&["--headless"]).unwrap();
        assert!(cli.headless);
        assert_eq!(cli.path, None);
    }

    #[test]
    fn print_flag_with_path() {
        let cli = parse(&["--print", "main.py"]).unwrap();
        assert!(cli.print);
        assert_eq!(cli.path, Some(PathBuf::from("main.py")));
    }

    #[test]
    fn update_flag() {
        assert!(parse(&["--update"]).unwrap().update);
    }

    #[test]
    fn exit_after_first_frame_flag() {
        let cli = parse(&["--exit-after-first-frame", "big.py"]).unwrap();
        assert!(cli.exit_after_first_frame);
        assert_eq!(cli.path, Some(PathBuf::from("big.py")));
        assert!(!parse(&["big.py"]).unwrap().exit_after_first_frame);
        assert!(matches!(
            parse(&["--exit-after-first-frame=1"]),
            Err(CliError::UnexpectedValue { .. })
        ));
    }

    #[test]
    fn exit_after_first_frame_is_hidden_from_help() {
        assert!(!help_text().contains("first-frame"));
    }

    #[test]
    fn version_flags() {
        assert!(parse(&["-v"]).unwrap().version);
        assert!(parse(&["--version"]).unwrap().version);
    }

    #[test]
    fn help_flags() {
        assert!(parse(&["-h"]).unwrap().help);
        assert!(parse(&["--help"]).unwrap().help);
    }

    #[test]
    fn flags_may_follow_path() {
        let cli = parse(&["file.txt", "--headless", "--print"]).unwrap();
        assert_eq!(cli.path, Some(PathBuf::from("file.txt")));
        assert!(cli.headless && cli.print);
    }

    #[test]
    fn double_dash_makes_dash_prefixed_path_positional() {
        let cli = parse(&["--", "--weird"]).unwrap();
        assert_eq!(cli.path, Some(PathBuf::from("--weird")));
    }

    #[test]
    fn unknown_long_option_is_an_error() {
        assert_eq!(
            parse(&["--bogus"]),
            Err(CliError::UnknownOption("--bogus".to_owned()))
        );
    }

    #[test]
    fn unknown_short_option_is_an_error() {
        assert_eq!(
            parse(&["-x"]),
            Err(CliError::UnknownOption("-x".to_owned()))
        );
    }

    #[test]
    fn value_on_flag_is_an_error() {
        assert_eq!(
            parse(&["--headless=yes"]),
            Err(CliError::UnexpectedValue {
                option: "--headless".to_owned(),
                value: "yes".to_owned()
            })
        );
    }

    #[test]
    fn second_path_is_an_error() {
        assert_eq!(
            parse(&["a.txt", "b.txt"]),
            Err(CliError::UnexpectedArgument("b.txt".to_owned()))
        );
    }

    #[test]
    fn missing_value_error_is_mapped() {
        // None of Affe's options take values, so exercise the mapping directly.
        let mapped = convert_error(lexopt::Error::MissingValue {
            option: Some("--out".to_owned()),
        });
        assert_eq!(
            mapped,
            CliError::MissingValue {
                option: "--out".to_owned()
            }
        );
        assert_eq!(mapped.to_string(), "option '--out' requires a value");
    }

    #[test]
    fn without_a_file_affe_says_how_to_run_it() {
        let text = no_file_text();
        let version = format!("This is affe - a full-fledged editor (version {VERSION}).\n");
        assert_eq!(
            text.strip_prefix(&version),
            Some("I need a file to open. Run me like this:\n\n  affe <file>\n\n")
        );
    }

    #[test]
    fn help_text_lists_all_flags() {
        let help = help_text();
        for needle in [
            "--headless",
            "--print",
            "--update",
            "-v, --version",
            "-h, --help",
            "[path]",
        ] {
            assert!(help.contains(needle), "help is missing {needle}");
        }
    }
}
