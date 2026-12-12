# private/

Files here stay on the developer's PC: `.gitignore` keeps everything in this folder except this note
out of the repository.

- `debug-password.txt`: the salted hash of the password for the developer's debug switch, written by
  `scripts/set-debug-password.py`. Builds made with it have the switch; builds without it don't.
