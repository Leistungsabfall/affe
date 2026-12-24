//! The help dialogs: Readme (F12), Changelog, License and third-party-licenses
//! (`handle_readme`, `handle_changelog`, `handle_license` and `handle_third_party_licenses` of
//! `149165e:src/handlers/actions.py`).
//!
//! The texts are the files of the repository root, embedded with `include_str!`, so there is one
//! source for them: `README.md`, `CHANGELOG.md`, `LICENSE` and `third-party-licenses.txt`. (The
//! Python editor read the same files from its project directory at run time.) The last section of
//! `third-party-licenses.txt` lists the licences of the syntaxes and themes that `two-face`
//! embeds; a test checks it against the `two-face` in use and regenerates it with
//! `AFFE_UPDATE_LICENSES=1`.
//!
//! Readme and Changelog are highlighted as Markdown (Python `MarkdownLexer`), License and
//! third-party-licenses are plain (`TextLexer`). The whole text is highlighted once, when the
//! dialog opens (see [`crate::highlight::oneshot`]).

use igel::Ui;
use igel::WidgetId;

use crate::highlight::oneshot;

use super::scroll;

const README: &str = include_str!("../../../../README.md");
const CHANGELOG: &str = include_str!("../../../../CHANGELOG.md");
const LICENSE: &str = include_str!("../../../../LICENSE");
const THIRD_PARTY_LICENSES: &str = include_str!("../../../../third-party-licenses.txt");

/// The embedded syntax whose highlighting the Markdown pages use.
const MARKDOWN: &str = "Markdown";

/// The text above the README in the Readme dialog (`handle_readme`): a line break, the three
/// indented lines of the help header, a blank line and the file name over a rule. The README
/// follows after a blank line.
const README_HEADER: &str = "
    Congratulations, you made it to the help page!
    You can scroll through this document using the page up/page down keys or the mouse wheel.
    Press Esc to close this dialog.

===========
README.md

";

/// One of the help dialogs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpPage {
    /// `README.md` under the help header (F12, Help > Readme).
    Readme,
    /// `CHANGELOG.md`.
    Changelog,
    /// `LICENSE`.
    License,
    /// `third-party-licenses.txt`.
    ThirdPartyLicenses,
}

impl HelpPage {
    /// The title of the dialog.
    pub fn title(self) -> &'static str {
        match self {
            HelpPage::Readme => "Readme",
            HelpPage::Changelog => "Changelog",
            HelpPage::License => "License",
            HelpPage::ThirdPartyLicenses => "third-party-licenses",
        }
    }

    /// Whether the page is highlighted as Markdown.
    pub fn is_markdown(self) -> bool {
        matches!(self, HelpPage::Readme | HelpPage::Changelog)
    }

    /// The text of the page.
    pub fn text(self) -> String {
        match self {
            HelpPage::Readme => readme_text(),
            HelpPage::Changelog => CHANGELOG.to_owned(),
            HelpPage::License => LICENSE.to_owned(),
            HelpPage::ThirdPartyLicenses => THIRD_PARTY_LICENSES.to_owned(),
        }
    }
}

/// The Readme dialog's text: the help header, then the README, then a line break
/// (`"\n    Congratulations…\n…README.md\n\n%s\n"`).
pub fn readme_text() -> String {
    format!("{README_HEADER}{README}\n")
}

/// Opens the dialog of `page` and returns its id (the float root).
pub fn open<M: Clone + 'static>(ui: &mut Ui<M>, page: HelpPage) -> WidgetId {
    let text = page.text();
    let spans = if page.is_markdown() {
        oneshot::highlight_named(&text, MARKDOWN)
    } else {
        None
    };
    scroll::open(ui, page.title(), &text, spans)
}

/// Keeps the last section of `third-party-licenses.txt` in sync with the licences `two-face`
/// reports for the syntaxes and themes it embeds.
#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::path::PathBuf;

    use two_face::acknowledgement::LicenseType;

    use super::THIRD_PARTY_LICENSES;

    /// The heading of the generated section; everything from it to the end of the file is
    /// generated.
    const HEADING: &str = "two-face (syntaxes and themes of bat)";

    /// The SPDX identifier of a licence (the style of the other sections of the file).
    fn spdx(ty: LicenseType) -> String {
        match ty {
            LicenseType::Mit => "MIT".to_owned(),
            LicenseType::Apache2 => "Apache-2.0".to_owned(),
            LicenseType::Bsd2Clause | LicenseType::Bsd2ClauseFreeBsd => "BSD-2-Clause".to_owned(),
            LicenseType::Bsd3Clause => "BSD-3-Clause".to_owned(),
            LicenseType::Unlicense => "Unlicense".to_owned(),
            LicenseType::Wtfpl => "WTFPL".to_owned(),
            other => format!("{other:?}"),
        }
    }

    /// The generated section: a short introduction, then one section per licence in the format of
    /// the rest of the file (title, `=` rule, `License:` line, blank line, text).
    fn two_face_section() -> String {
        let listing = two_face::acknowledgement::listing();
        let mut out = format!(
            "{HEADING}\n{}\n\n\
             The syntax definitions and themes of bat that require an acknowledgement, as listed\n\
             by the two-face crate. Most of the code for generating the theme and syntax dumps\n\
             along with the curation of the themes and syntaxes is taken from the bat project\n\
             (https://github.com/sharkdp/bat).\n",
            "=".repeat(HEADING.len()),
        );
        for license in listing.for_syntaxes().iter().chain(listing.for_themes()) {
            let title = license.rel_path.display().to_string();
            let text: Vec<&str> = license.text.lines().map(str::trim_end).collect();
            let _ = write!(
                out,
                "\n{title}\n{}\nLicense: {}\n\n{}\n",
                "=".repeat(title.chars().count()),
                spdx(license.ty),
                text.join("\n").trim_matches('\n'),
            );
        }
        out
    }

    #[test]
    fn the_two_face_section_of_third_party_licenses_is_up_to_date() {
        let section = two_face_section();
        let marker = format!("\n\n{HEADING}\n");
        let head = THIRD_PARTY_LICENSES
            .find(&marker)
            .map_or(THIRD_PARTY_LICENSES.trim_end(), |at| {
                &THIRD_PARTY_LICENSES[..at]
            });
        let expected = format!("{head}\n\n{section}");
        if expected == THIRD_PARTY_LICENSES {
            return;
        }
        if std::env::var_os("AFFE_UPDATE_LICENSES").is_some() {
            let path =
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../third-party-licenses.txt");
            std::fs::write(&path, expected).expect("third-party-licenses.txt can be written");
            return;
        }
        panic!(
            "the \"{HEADING}\" section of third-party-licenses.txt does not match the licences of \
             the two-face crate in use; regenerate it with \
             `AFFE_UPDATE_LICENSES=1 cargo test -p affe --lib two_face_section`"
        );
    }
}
