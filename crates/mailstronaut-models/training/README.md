# The attention classifier

`../models/attention.bin` decides whether a message wants something from its reader. It is a small
linear classifier (four kinds, 385 numbers each) on top of the pinned sentence encoder.

Everything needed to rebuild it is in this repository:

- `attention.tsv`: the training examples, one per line: kind, subject, body. All of them are invented,
  in English, French and Italian. No real mail belongs here.
- `../examples/train_attention.rs`: the trainer. It has no random numbers, so the same examples always
  give the same weights.
- `../models/minilm.json`: the hashes of the encoder it builds on.

Rebuild it with every input pinned, and see in the log how it compares to the committed weights:

```sh
nix build .#attention-weights --print-build-logs
cmp result/attention.bin crates/mailstronaut-models/models/attention.bin
```

After changing the examples, train in place, raise `ATTENTION_REVISION` in `../src/attention.rs` so that
stored results are replaced, and check the result against messages it was not trained on:

```sh
model=$(nix build --no-link --print-out-paths .#semantic-model)
nix develop --command cargo run --release -p mailstronaut-models --example train_attention -- "$model"
MAILSTRONAUT_TEST_MODEL_DIR="$model" nix develop --command \
  cargo test --release -p mailstronaut-models --test attention -- --ignored --nocapture
```
