//! What the headers of mail by a list or a program say about why it was sent.

use std::collections::BTreeSet;

use mail_parser::{Message, MessageParser};

/// Why the reader gets it, where they are meant and not just subscribed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Personal {
    /// Something was given to them to do.
    Assigned,
    /// Their review is asked for.
    ReviewAsked,
    /// The text names them.
    Mentioned,
    /// It answers what they wrote, opened or were given.
    Answered,
    /// It went to a list and to them by themselves.
    Addressed,
}

/// The headers of one message, as far as they tell this.
#[expect(
    clippy::struct_excessive_bools,
    reason = "Each is found on its own and none excludes another."
)]
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Notice {
    /// A list or a program sent it.
    pub automated: bool,
    /// It went to many at once, as offers do, and not by a website for software.
    pub mailing: bool,
    /// People talk to each other in it, and a list or a website passes that on.
    pub conversation: bool,
    /// Why the website says that it sends this.
    pub reason: Option<Personal>,
    /// The names that the reader has on that website, in small letters.
    pub handles: Vec<String>,
    /// Where one writes to the whole list, in small letters.
    pub list: Option<String>,
    /// A program acted, and nobody wrote this.
    pub robot: bool,
    /// What it is about, by name: the project, the branch.
    pub names: BTreeSet<String>,
}

/// Websites for software, which put their name into headers of their own.
const FORGES: [&str; 4] = ["github", "gitlab", "gitea", "forgejo"];

/// Who added a header: `gitlab` for `x-gitlab-project`.
pub(super) fn maker(header: &str) -> Option<&str> {
    header.strip_prefix("x-")?.split('-').next()
}

pub(super) fn is_forge(maker: &str) -> bool {
    FORGES.contains(&maker)
}

/// How websites say why they send something: `X-GitHub-Reason: assign`,
/// `X-GitLab-NotificationReason: assigned`. Other values mean no more than a subscription. Some
/// websites put the kind of the page in the same header, so only the value counts.
fn reason(value: &str) -> Option<Personal> {
    Some(match value {
        "assign" | "assigned" | "assignedto" => Personal::Assigned,
        "review_requested" => Personal::ReviewAsked,
        "mention" | "mentioned" | "directly_addressed" => Personal::Mentioned,
        "author" => Personal::Answered,
        _ => return None,
    })
}

/// These belong to something that happened, and not to a conversation.
const EVENTS: [&str; 2] = ["ci_activity", "security_alert"];

impl Notice {
    /// Read the headers at the start of an original.
    #[must_use]
    pub fn of(raw: &[u8]) -> Self {
        MessageParser::new()
            .parse_headers(raw)
            .map_or_default(|message| Self::read(&message))
    }

    fn read(message: &Message<'_>) -> Self {
        let all: Vec<(String, String)> = (message.headers().iter())
            .map(|header| {
                let value = String::from_utf8_lossy(header.raw_value());
                let name = header.name().as_str().to_ascii_lowercase();
                (name, value.trim().to_lowercase())
            })
            .collect();
        let value = |name: &str| {
            let mut found = all.iter().filter(|(known, _)| known == name);
            found.next().map(|(_, value)| value.as_str())
        };
        // Whoever pretends to be a website can write these headers as well.
        let forged =
            value("authentication-results").is_some_and(|value| value.contains("dmarc=fail"));
        let said = (all.iter())
            .filter(|(name, _)| name.ends_with("-reason") || name.ends_with("-notificationreason"))
            .map(|(_, value)| value.as_str())
            // GitHub writes it as one of the people who get a copy, too.
            .chain(value("cc").into_iter().flat_map(|people| {
                let copies = people.split([',', '<', '>', ' ']);
                copies.filter_map(|one| one.strip_suffix("@noreply.github.com"))
            }))
            .collect::<Vec<_>>();
        let about = |name: &String| {
            name.starts_with("x-")
                && ["-issue", "-mergerequest", "-pull"].iter().any(|part| {
                    name.find(part).is_some_and(|at| {
                        // Not in the middle of another word.
                        let rest = &name[at + part.len()..];
                        rest.is_empty() || rest.starts_with(['-', 'i'])
                    })
                })
        };
        let list_id = value("list-id").is_some();
        let answers = value("in-reply-to").is_some() || value("references").is_some();
        let event = said.iter().any(|said| EVENTS.contains(said));
        let list = value("list-post").and_then(|value| {
            let (_, address) = value.split_once("mailto:")?;
            Some(address.split(['>', '?']).next()?.trim().to_owned())
        });
        let conversation = !event
            && (said.iter().any(|said| reason(said).is_some())
                || list.is_some()
                || value("x-jira-fingerprint").is_some()
                || all.iter().any(|(name, _)| about(name))
                || list_id && answers);
        let sent_itself = value("auto-submitted");
        let to_many = ["list-unsubscribe", "feedback-id"]
            .iter()
            .any(|name| value(name).is_some())
            || value("precedence") == Some("bulk");
        let forge = all
            .iter()
            .any(|(name, _)| maker(name).is_some_and(is_forge));
        let names = (all.iter())
            .filter(|(name, value)| {
                name == "list-id" || name.starts_with("x-") && !value.contains(char::is_whitespace)
            })
            .flat_map(|(_, value)| value.split(|character: char| !character.is_alphanumeric()))
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect();
        Self {
            automated: ["list-unsubscribe", "list-id", "feedback-id"]
                .iter()
                .any(|name| value(name).is_some())
                || value("precedence")
                    .is_some_and(|value| ["bulk", "list", "junk"].contains(&value))
                || sent_itself.is_some_and(|value| value != "no"),
            mailing: to_many && !forge && sent_itself.is_none(),
            conversation,
            reason: (said.iter().filter(|_| !forged && !event)).find_map(|said| reason(said)),
            handles: (all.iter())
                .filter(|(name, _)| name.starts_with("x-") && name.ends_with("-recipient"))
                .map(|(_, value)| value.trim_start_matches('@').to_owned())
                .filter(|handle| !handle.is_empty() && !handle.contains(['@', ' ']))
                .collect(),
            list,
            robot: value("from").is_some_and(|from| from.contains("[bot]"))
                || value("x-github-sender").is_some_and(|sender| sender.ends_with("[bot]"))
                || sent_itself.is_some_and(|value| value.starts_with("auto-replied")),
            names,
        }
    }
}

/// Whether a text addresses somebody by one of these names, as in `@name`.
#[must_use]
pub fn mentions(text: &str, handles: &[String]) -> bool {
    let text = text.to_lowercase();
    handles.iter().any(|handle| {
        let name = format!("@{handle}");
        text.match_indices(&name).any(|(at, _)| {
            let word = |character: char| character.is_alphanumeric() || "-_".contains(character);
            // Neither part of a longer name nor of an address.
            !text[..at].ends_with(word) && !text[at + name.len()..].starts_with(word)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(headers: &str) -> Notice {
        Notice::of(format!("From: Forge <a@forge.example>\r\n{headers}\r\n\r\n").as_bytes())
    }

    #[test]
    fn a_website_says_why_it_writes() {
        for (headers, reason) in [
            (
                "X-GitHub-Reason: review_requested",
                Some(Personal::ReviewAsked),
            ),
            (
                "Cc: acme/api <api@noreply.github.com>, Assign <assign@noreply.github.com>",
                Some(Personal::Assigned),
            ),
            (
                "X-GitLab-NotificationReason: mentioned",
                Some(Personal::Mentioned),
            ),
            (
                "X-GitHub-Reason: subscribed\r\nList-Id: x <x>\r\nReferences: <1@x>",
                None,
            ),
            // The kind of the page, and not a reason.
            ("X-Gitea-Reason: issue\r\nX-Gitea-Issue-ID: 4", None),
            (
                "X-GitHub-Reason: assign\r\nAuthentication-Results: mx; dmarc=fail",
                None,
            ),
        ] {
            let notice = notice(headers);
            assert_eq!(notice.reason, reason, "{headers}");
            assert!(notice.conversation, "{headers}");
        }
    }

    #[test]
    fn what_a_program_did_is_no_conversation() {
        for headers in [
            "List-Id: acme/api <1.api.acme.forge.example>\r\nX-GitLab-Pipeline-Status: failed",
            "X-GitHub-Reason: ci_activity\r\nList-Id: x <x>\r\nReferences: <1@x>",
            "List-Unsubscribe: <https://shop.example/out>",
            "Auto-Submitted: auto-generated",
        ] {
            let notice = notice(headers);
            assert!(!notice.conversation, "{headers}");
            assert!(notice.automated, "{headers}");
        }
        assert_eq!(notice("Subject: Hello"), Notice::default());
        let api = notice(
            "List-Id: acme/api <1.api.acme.forge.example>\r\nX-Ref: dev-1\r\nX-Text: more words",
        );
        assert!(
            api.names.contains("api") && api.names.contains("dev") && !api.names.contains("more")
        );
    }

    #[test]
    fn an_offer_goes_to_many_and_a_failed_job_does_not() {
        const LEAVE: &str = "List-Unsubscribe: <https://shop.example/out>";
        assert!(notice(LEAVE).mailing);
        assert!(!notice(&format!("{LEAVE}\r\nX-GitHub-Reason: ci_activity")).mailing);
        assert!(!notice(&format!("{LEAVE}\r\nAuto-Submitted: auto-generated")).mailing);
        assert!(!notice("Subject: Backup failed").mailing);
    }

    #[test]
    fn a_name_counts_only_as_a_whole() {
        let ada = [String::from("ada")];
        assert!(mentions("Thanks @Ada, that works", &ada));
        assert!(!mentions("Thanks @ada-lovelace", &ada));
        assert!(!mentions("Write to me@ada", &ada));
        assert!(!mentions("Thanks Ada", &ada));
        assert_eq!(notice("X-GitHub-Recipient: ada").handles, ["ada"]);
    }

    #[test]
    fn a_list_says_where_it_is_reached() {
        let notice = notice("List-Post: <mailto:Talk@lists.example?x=1>");
        assert_eq!(notice.list.as_deref(), Some("talk@lists.example"));
        assert!(notice.conversation);
    }
}
