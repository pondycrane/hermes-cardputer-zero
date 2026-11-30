"""zeroconf — layered configuration for zremote, the Pi-side capture tool.

The Rust client has its own config layer (`tinyhermes-core` /
`tinyhermes-transport`); this module remains because `zremote` still reads the
same deployment values over SSH.  Nothing in this repo is a credential, and
nothing in the code is a deployment value either: hosts, ports, paths and any
token come from config.  That is what makes the gitleaks gate meaningful — a
secret pasted into the source is refused by the hook, so the source must have
somewhere else to get one.

Precedence (highest wins):

  1. environment   ZERO_HOST, ZERO_USER, ZERO_KEY, ZERO_GATEWAY_HOSTS, ...
  2. config file   $ZERO_CONFIG, else the first that exists of
                     ./tinyhermes.toml            (next to the script)
                     ~/.config/tinyhermes/config.toml
                     ~/.config/zeroagent/config.toml   (legacy fallback)
                     /etc/tinyhermes/config.toml
                     /etc/zeroagent/config.toml        (legacy fallback)
  3. defaults      below — enough to run against the usual LAN setup

A config file that holds a secret (any key ending in `token`, `password` or
`secret`, or a `*_file` pointing at one) must be mode 0600 and owned by the
running user; otherwise loading fails rather than quietly using a world-readable
credential.  Values may be given inline in that file, or as `token_file` /
`token_env` indirection so the secret itself can live in a 0600 file or the
environment instead of the config.

Import from zremote:

    from zeroconf import CFG
    CFG["gateway"]["hosts"]

`CFG` is a plain nested dict, resolved once at import.  Missing or unreadable
config is not fatal — defaults apply, so the app still starts on a fresh
machine.
"""
import os
import stat
import sys

try:
    import tomllib
except ImportError:                      # py<3.11: config still optional
    tomllib = None

DEFAULTS = {
    "device": {
        "fb": "/dev/fb0",
        "keypad": "/dev/input/by-path/platform-3f804000.i2c-event",
        "ctl_sock": "/tmp/tinyhermes.sock",
    },
    "gateway": {
        "hosts": ["selfhost.tailab9655.ts.net", "192.168.50.153"],
        "user": "pondycrane",
        "ssh_key": "~/.ssh/id_ed25519",
        "hermes": "/home/pondycrane/.local/bin/hermes",
        "local_port": 48630,
        "remote_port": 48629,
        "ssh_ctl": "/tmp/tinyhermes-ssh.sock",
        # the ticket is minted by `hermes gateway attach` at runtime and held
        # in memory only — it is never a config value and never on disk
    },
    "remote": {                          # zremote, run from the other machine
        "host": "192.168.50.132",
        "user": "pondycrane",
        "ssh_key": "~/.ssh/pi_cluster_key",
        "pidfile": "/tmp/tinyhermes.pid",
        "log": "/tmp/tinyhermes.log",
    },
}

# env var -> (section, key, type)
ENV = {
    "ZERO_HOST":        ("remote", "host", str),
    "ZERO_USER":        ("remote", "user", str),
    "ZERO_KEY":         ("remote", "ssh_key", str),
    "ZERO_FB":          ("device", "fb", str),
    "ZERO_KEYPAD":      ("device", "keypad", str),
    "ZERO_CTL_SOCK":    ("device", "ctl_sock", str),
    "ZERO_GATEWAY_HOSTS": ("gateway", "hosts", "list"),
    "ZERO_GATEWAY_USER":  ("gateway", "user", str),
    "ZERO_GATEWAY_KEY":   ("gateway", "ssh_key", str),
    "ZERO_HERMES":        ("gateway", "hermes", str),
    "ZERO_LOCAL_PORT":    ("gateway", "local_port", int),
    "ZERO_REMOTE_PORT":   ("gateway", "remote_port", int),
}

SECRET_SUFFIXES = ("token", "password", "secret", "passphrase")


def _candidate_paths():
    here = os.path.dirname(os.path.abspath(__file__))
    out = []
    env = os.environ.get("ZERO_CONFIG")
    if env:
        out.append(os.path.expanduser(env))
    out += [
        os.path.join(here, "tinyhermes.toml"),
        os.path.expanduser("~/.config/tinyhermes/config.toml"),
        # The retired Python client's file stays readable so an existing
        # deployment keeps working without a second copy.
        os.path.expanduser("~/.config/zeroagent/config.toml"),
        "/etc/tinyhermes/config.toml",
        "/etc/zeroagent/config.toml",
    ]
    return out


def _is_secret_key(k):
    return isinstance(k, str) and k.lower().endswith(SECRET_SUFFIXES)


def _walk_secrets(d, prefix=""):
    """Yield the dotted path of every secret-bearing key in a nested dict."""
    for k, v in d.items():
        path = "%s.%s" % (prefix, k) if prefix else k
        if isinstance(v, dict):
            for sub in _walk_secrets(v, path):
                yield sub
        elif _is_secret_key(k) and v:
            yield path


def _check_mode(path, secrets):
    """A config carrying a secret must not be readable by anyone else."""
    if not secrets:
        return
    st = os.stat(path)
    if st.st_mode & (stat.S_IRGRP | stat.S_IROTH):
        raise SystemExit(
            "zeroconf: %s holds a secret (%s) but is readable by group/other.\n"
            "  chmod 600 %s\n"
            "  (or move the secret to a *_file / *_env reference)"
            % (path, ", ".join(secrets), path))
    if st.st_uid != os.getuid():
        raise SystemExit("zeroconf: %s is owned by uid %d, not the running user"
                         % (path, st.st_uid))


def _resolve_secret(value, section, key, cfg):
    """A secret may be inline, or referenced by `*_file` / `*_env`.

    The indirection wins when present: the point is that the secret itself can
    live in a 0600 file or the environment rather than in the config text.
    """
    fkey, ekey = key + "_file", key + "_env"
    if fkey in cfg:
        p = os.path.expanduser(cfg[fkey])
        try:
            st = os.stat(p)
        except OSError as e:
            raise SystemExit("zeroconf: %s points at %s (%s)"
                             % (path_of(section, fkey), p, e))
        if st.st_mode & (stat.S_IRGRP | stat.S_IROTH):
            raise SystemExit("zeroconf: %s is group/other readable; chmod 600"
                             % p)
        with open(p) as fh:
            return fh.read().strip()
    if ekey in cfg:
        v = os.environ.get(cfg[ekey])
        if v is None:
            raise SystemExit("zeroconf: %s names env var %s, which is unset"
                             % (path_of(section, ekey), cfg[ekey]))
        return v
    return value


def path_of(section, key):
    return "%s.%s" % (section, key)


def _merge(base, overlay):
    for k, v in overlay.items():
        if isinstance(v, dict) and isinstance(base.get(k), dict):
            _merge(base[k], v)
        else:
            base[k] = v


def load():
    cfg = {s: dict(v) for s, v in DEFAULTS.items()}
    cfg["gateway"]["hosts"] = list(DEFAULTS["gateway"]["hosts"])  # own the list

    loaded_from = None
    if tomllib is not None:
        for p in _candidate_paths():
            if not os.path.isfile(p):
                continue
            try:
                with open(p, "rb") as fh:
                    raw = tomllib.load(fh)
            except (OSError, tomllib.TOMLDecodeError) as e:
                sys.stderr.write("zeroconf: %s unreadable (%s) — using defaults\n"
                                 % (p, e))
                break
            secrets = list(_walk_secrets(raw))
            _check_mode(p, secrets)
            for sec, vals in raw.items():
                if sec not in cfg:
                    sys.stderr.write("zeroconf: unknown section [%s] in %s\n"
                                     % (sec, p))
                    continue
                if not isinstance(vals, dict):
                    sys.stderr.write("zeroconf: [%s] must be a table in %s\n"
                                     % (sec, p))
                    continue
                for k, v in vals.items():
                    if _is_secret_key(k):
                        cfg[sec][k] = _resolve_secret(v, sec, k, vals)
                    else:
                        cfg[sec][k] = v
                # `token_file` / `token_env` name a secret that lives elsewhere:
                # resolve them into the base key so callers only see `token`.
                for k in vals:
                    if k.endswith("_file"):
                        base = k[:-5]
                    elif k.endswith("_env"):
                        base = k[:-4]
                    else:
                        continue
                    if _is_secret_key(base) and not vals.get(base):
                        cfg[sec][base] = _resolve_secret(None, sec, base, vals)
            loaded_from = p
            break

    for env, (sec, key, typ) in ENV.items():
        v = os.environ.get(env)
        if v is None:
            continue
        if typ == "list":
            cfg[sec][key] = [x.strip() for x in v.split(",") if x.strip()]
        elif typ is int:
            try:
                cfg[sec][key] = int(v)
            except ValueError:
                sys.stderr.write("zeroconf: %s=%r is not an integer\n" % (env, v))
        else:
            cfg[sec][key] = v

    # paths expand once, here, so callers never deal with "~"
    for sec in ("device", "gateway", "remote"):
        for k, v in cfg[sec].items():
            if isinstance(v, str) and ("key" in k or "path" in k or k in
                                       ("hermes", "fb", "keypad", "ctl_sock",
                                        "ssh_ctl", "log", "pidfile")):
                cfg[sec][k] = os.path.expanduser(v)

    cfg["_loaded_from"] = loaded_from
    return cfg


CFG = load()

if __name__ == "__main__":               # `python3 zeroconf.py` = show effective
    import json
    print(json.dumps({k: v for k, v in CFG.items()}, indent=2, sort_keys=True))
