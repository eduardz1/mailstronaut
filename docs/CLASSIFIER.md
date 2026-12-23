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
to `priority.maxTtlHours`. Only unread inbox mail of the last 30 days is looked at, newest first.

## How good it is

On the messages in `experiments/p09-priority` (the classifier was not trained on them, but the weights of the
rules were adjusted after seeing the first result):

| Held-out set | Rules alone | Rules and classifier |
| --- | --- | --- |
| 72 ordinary messages | precision 0.95, recall 1.00 | precision 1.00, recall 0.98 |
| 18 harder ones, without the usual words | precision 0.50, recall 0.11 | precision 0.69, recall 1.00 |

All of these are invented too. What still goes wrong is a request that somebody else has to answer.
`crates/mailstronaut-models/tests/attention.rs` repeats the measurement.

A zero-shot model that judges whether one sentence follows from another (MiniLM L6 for NLI) was tried
first. It marked more ordinary mail than the rules did alone, so it is not used.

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
