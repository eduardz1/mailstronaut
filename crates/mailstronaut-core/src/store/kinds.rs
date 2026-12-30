//! Which mail of a program is like the mail it sent before, by the words of the subject.

use std::collections::BTreeSet;

/// How something went, as the subject says it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Outcome {
    Bad,
    Good,
}

const BAD: &[&str] = &[
    // English
    "failed",
    "failure",
    "failing",
    "fails",
    "error",
    "errors",
    "broken",
    "down",
    "expired",
    "unreachable",
    "unavailable",
    "critical",
    "warning",
    "rejected",
    "declined",
    "suspended",
    "overdue",
    "unsuccessful",
    "exceeded",
    "offline",
    "crashed",
    "incident",
    // French
    "échec",
    "échoué",
    "échouée",
    "erreur",
    "erreurs",
    "expiré",
    "expirée",
    "indisponible",
    "critique",
    "refusé",
    "refusée",
    "suspendu",
    "suspendue",
    "impayé",
    "panne",
    // Italian
    "fallito",
    "fallita",
    "fallimento",
    "errore",
    "errori",
    "scaduto",
    "scaduta",
    "critico",
    "allarme",
    "rifiutato",
    "rifiutata",
    "sospeso",
    "sospesa",
    "guasto",
    // German
    "fehlgeschlagen",
    "fehler",
    "gescheitert",
    "abgelaufen",
    "ausfall",
    "kritisch",
    "warnung",
    "abgelehnt",
    "gesperrt",
    "störung",
    // Spanish
    "fallado",
    "fallida",
    "fallido",
    "fallo",
    "caducado",
    "caducada",
    "vencido",
    "rechazado",
    "rechazada",
    "suspendido",
    "suspendida",
];

const GOOD: &[&str] = &[
    "fixed",
    "successful",
    "successfully",
    "succeeded",
    "success",
    "passed",
    "recovered",
    "resolved",
    "restored",
    "online",
    "réussi",
    "réussie",
    "succès",
    "résolu",
    "résolue",
    "rétabli",
    "corrigé",
    "riuscito",
    "riuscita",
    "successo",
    "risolto",
    "risolta",
    "ripristinato",
    "corretto",
    "erfolgreich",
    "behoben",
    "gelöst",
    "wiederhergestellt",
    "correcto",
    "exitoso",
    "éxito",
    "resuelto",
    "resuelta",
    "restablecido",
];

/// Words that say nothing about what a message is about.
const FILLERS: &[&str] = &[
    "the", "for", "and", "your", "you", "has", "have", "was", "are", "with", "from", "been",
    "this", "that", "not", "les", "des", "pour", "votre", "vos", "une", "est", "été", "avec",
    "sur", "dans", "par", "della", "del", "per", "tuo", "tua", "una", "con", "dal", "nel", "stato",
    "stata", "der", "die", "das", "für", "und", "ihr", "ihre", "ist", "von", "mit", "wurde", "los",
    "las", "para", "por", "sus", "sido", "fwd", "aw", "tr",
];

/// The subject of a message, taken apart.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Kind {
    /// What it is about, without what is new each time, as numbers are.
    words: BTreeSet<String>,
    pub(super) outcome: Option<Outcome>,
}

impl Kind {
    pub(super) fn of(subject: &str) -> Self {
        let subject = subject.to_lowercase();
        let mut words = BTreeSet::new();
        let mut outcome = None;
        for token in subject.split_whitespace() {
            let token = token.trim_matches(|character: char| !character.is_alphanumeric());
            if token
                .contains(|character: char| character.is_numeric() || "@/\\_".contains(character))
            {
                continue;
            }
            for word in token.split(|character: char| !character.is_alphanumeric()) {
                // Bad news stays bad, also in "error fixed" of a list of several.
                if BAD.contains(&word) {
                    outcome = Some(Outcome::Bad);
                } else if GOOD.contains(&word) {
                    outcome = outcome.or(Some(Outcome::Good));
                } else if word.chars().count() > 2 && !FILLERS.contains(&word) {
                    words.insert(word.to_owned());
                }
            }
        }
        Self { words, outcome }
    }

    /// Whether an earlier message was of this kind: it went the same way, and said most of the
    /// words. The names of what this one is about do not count, and the earlier one may have others.
    pub(super) fn is_like(&self, earlier: &Self, names: &BTreeSet<String>) -> bool {
        let general: Vec<_> = self.words.difference(names).collect();
        let words = if general.is_empty() {
            self.words.iter().collect()
        } else {
            general
        };
        let shared = words.iter().filter(|word| earlier.words.contains(**word));
        self.outcome == earlier.outcome && shared.count() * 5 >= words.len() * 3
    }

    /// Whether this tells that all is well again with what the other one told of.
    pub(super) fn settles(&self, failure: &Self) -> bool {
        self.outcome == Some(Outcome::Good)
            && failure.outcome == Some(Outcome::Bad)
            && self.words == failure.words
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mail_of_one_kind_differs_in_numbers_and_names_only() {
        for (one, other, like) in [
            (
                "api | Failed pipeline for main | 1a2b3c4d",
                "api | Failed pipeline for feature/login | 99ff00aa",
                true,
            ),
            (
                "api | Failed pipeline for main | 1a2b3c4d",
                "api | Fixed pipeline for main | 99ff00aa",
                false,
            ),
            (
                "Backup of nas failed (12 errors)",
                "Backup of nas failed",
                true,
            ),
            ("nas is down", "web is down", false),
            (
                "Votre facture de novembre est disponible",
                "Votre facture d'octobre est disponible",
                true,
            ),
            (
                "Your parcel is on its way",
                "Your password was changed",
                false,
            ),
        ] {
            let names = BTreeSet::new();
            assert_eq!(
                Kind::of(one).is_like(&Kind::of(other), &names),
                like,
                "{one} / {other}"
            );
        }
        let (api, web) = (
            "api-gateway | Failed pipeline for main",
            "web | Failed pipeline for dev",
        );
        let names = ["api", "gateway", "main"].map(String::from).into();
        assert!(Kind::of(api).is_like(&Kind::of(web), &names));
        assert!(!Kind::of(api).is_like(&Kind::of(web), &BTreeSet::new()));
    }

    #[test]
    fn a_fix_settles_only_what_it_is_about() {
        let fixed = Kind::of("api | Fixed pipeline for main | 99ff00aa");
        assert!(fixed.settles(&Kind::of("api | Failed pipeline for main | 1a2b3c4d")));
        assert!(!fixed.settles(&Kind::of("api | Failed pipeline for dev | 1a2b3c4d")));
        assert!(!fixed.settles(&fixed));
    }
}
