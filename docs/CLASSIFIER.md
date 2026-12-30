# Finding what needs attention

Two things that are each cheap and wrong in different ways decide together, on this computer:

1. **A small classifier on top of the sentence encoder that search uses.** It reads the beginning of
   what the sender wrote, without quoted mail, and says how likely it is a task, a problem, a notice
   or a promotion. It is 6 kB of weights, trained on 291 invented messages in English, French and
   Italian. The data, the trainer and how to rebuild it are in
   [`crates/mailstronaut-models/training`](../crates/mailstronaut-models/training/README.md).
2. **Rules that a person can check.** Mail that a list or a program sent, as its headers say, has to be
   far more convincing. It counts in favour of a message that you have written to its sender before, and
   that it asks for something by a day which is still ahead. "No action needed" settles it, and so does
   a deadline that had already passed.

A message leaves the group when it is dismissed, answered or past its time, and one without a deadline
also when it is read. Without a deadline it stays seven days if a person wrote it and three if not, up
to `priority.maxTtlHours`.

**Mail that was there before** is looked at like new mail, so the group is right from the first day. All
mail of the last year in the inbox and in folders of one's own is looked at, newest first. Where it was read or is
older than 30 days, only a day that is still ahead can put it into the group. Looking for one takes about
0.1 ms for a message, and the model is only asked about those that have one. When the history of a folder was fetched, what was judged without it is judged
again.

## Mail from programs

A failed pipeline is worth a look when the last one was months ago, and is not when there is one every day.
So for mail that a list or a program sent, what came before it decides, and not its words alone
(`store/history.rs`). This needs no folder and no rule, and works for build servers as for backups, monitors or banks.

- **Of the same kind** is mail of the same sender about the same thing. The subjects are compared without
  numbers, addresses and what only names a project or a branch, and at least 60% of the words have to be the same. A success
  is never the same kind as a failure (`store/kinds.rs`).
- **Unusual** is the first of its kind after a month of quiet, or after twice the usual time between two
  of them if that is longer. The sender has to be known for a month: from a new one everything would be
  unusual. The first failure after a fix is unusual again if the trouble began in the last three days.
- **What is unusual and bad** needs attention. If the program wrote to the reader alone, words such as "failed" are
  enough. A mailing also uses such words to sell something, so there the model has to agree, with
  at least 0.45 for a task and a problem together.
- **What is unusual and not bad** needs attention only if the model finds a problem in it.
- **What is usual** never does. Neither does a failure for which a success came later.

## Conversations on websites and lists

Whoever follows a project gets everything that others say there. Such a message needs attention only if it
is meant for the reader (`mime/notice.rs`, `store/personal.rs`):

- it was assigned to them, or their review is asked for,
- it names them, by the name they have on the website or by their full name,
- it replies to what they wrote or opened, or something that was given to them,
- it went to them by themselves and not only to the list.

GitHub, GitLab, Gitea and Forgejo say in the headers why they send something. If the server found that the sender
is not who they say, these headers count for nothing. The reason stands above the text of the opened message.

## In folders of one's own

Mail that a [rule](CONFIGURATION.md#rules-that-sort-mail) or somebody else put into a folder is judged like mail in the inbox. What
needs attention there is also at the top of the inbox, and only that is announced on the desktop. A rule can
say `attention = "always"` or `"never"`, and then nothing else is asked.

## How good it is

On the messages in `checks/priority` (the classifier was not trained on them, but the weights of the
rules were adjusted after seeing the first result):

| Held-out set | Rules alone | Rules and classifier |
| --- | --- | --- |
| 72 ordinary messages | precision 0.95, recall 1.00 | precision 1.00, recall 0.98 |
| 18 harder ones, without the usual words | precision 0.50, recall 0.11 | precision 0.69, recall 1.00 |

All of these are invented too. What still goes wrong is a request that somebody else has to answer.
`crates/mailstronaut-models/tests/attention.rs` repeats the measurement.

A zero-shot model that judges whether one sentence follows from another (MiniLM L6 for NLI) was tried
first. It marked more ordinary mail than the rules did alone, so it is not used.

The same file has 16 invented messages of programs with bad news and 16 offers that use the same words ("your
discount expired"). From a program that writes to the reader alone, all the news is shown. If all of
them were mailings, 13 of the 16 would be, and none of the offers.

**What is not recognised:** an answer on a website of which the mail does not say that it is for the
reader, as GitLab does for a comment without a mention; words for success and failure outside English,
French, Italian, German and Spanish; and mail of the same kind in languages that write no spaces between words.

## Deadlines

Rules find them, in English, French and Italian. No model does. `mailstronaut-priority/src/deadline.rs`
prefers missing one over inventing one:

- A date counts only with a word such as "by", "avant le" or "entro" right before it, in the same
  clause. A meeting, a flight or the date of an invoice is no deadline.
- "Tomorrow" is relative to when the message was written, not to when it was received or read. If that
  date differs from the server's by more than two days, the server's counts.
- A date without a year is the next one within half a year. Otherwise it has passed.
- A date without a time lasts to the end of that day in the zone of the message, or in the configured one
  if the message does not say.
- What cannot be resolved for certain is shown as uncertain, and decides nothing.

The reader shows the sentence a date was found in. A date the user corrected always wins.
