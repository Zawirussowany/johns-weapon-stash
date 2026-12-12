#!/usr/bin/env python3
"""Set the password of the developer's debug switch, which skips the AI proof check for testing.

Writes private/debug-password.txt: a salted PBKDF2-SHA256 hash of the password, never the password
itself. The next build embeds the hash (crates/jws-core/build.rs). The private folder stays out of the
public repository, so builds made by others have no switch. Run it again to change the password;
delete the file to build without the switch.
"""
import getpass
import hashlib
import os
import pathlib
import sys

ITERATIONS = 600_000


def main() -> int:
    first = getpass.getpass("New debug password: ")
    if len(first) < 12:
        print("Use at least 12 characters; a few unrelated words are best.")
        return 1
    if getpass.getpass("The same again: ") != first:
        print("They don't match; nothing was changed.")
        return 1
    salt = os.urandom(16)
    digest = hashlib.pbkdf2_hmac("sha256", first.encode("utf-8"), salt, ITERATIONS, 32)
    out = pathlib.Path(__file__).resolve().parent.parent / "private" / "debug-password.txt"
    out.parent.mkdir(exist_ok=True)
    out.write_text(f"pbkdf2-sha256${ITERATIONS}${salt.hex()}${digest.hex()}\n", encoding="ascii")
    if os.name == "posix":
        os.chmod(out, 0o600)
    print(f"Saved the hash in {out}. Build the app again to use it.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
