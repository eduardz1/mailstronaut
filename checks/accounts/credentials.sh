#!/usr/bin/env bash
# One test of passwords and sign-ins against a real keyring service, then what remains without it:
#   bash checks/private-session.sh bash checks/accounts/credentials.sh TEST_PROGRAM TEST
# CREDENTIAL_TESTS is the compiled `credentials` test.
set -euo pipefail
root=${MAILSTRONAUT_SECRET_TEST_ROOT:?run through checks/private-session.sh}
"${1:?test program}" "${2:?test}" --exact --ignored --nocapture
# Without the service nothing is stored anywhere else.
kill "$(cat "$root/keyring.pid")"
stored() { find "$root/data" -type f -exec sha256sum '{}' + | sort; }
before=$(stored)
"$CREDENTIAL_TESTS" private_missing_service_fails_closed --exact --ignored --nocapture
[[ $(stored) == "$before" ]]
python3 - "$root/data" <<'PY'
import pathlib, sys
files = list(pathlib.Path(sys.argv[1]).rglob('*.keyring'))
assert files, 'the test stored nothing in the keyring'
for path in files:
    data = path.read_bytes().lower()
    # Every made-up password and token of the tests contains this word.
    assert b'synthetic-' not in data, 'a password is readable in the keyring file'
PY
