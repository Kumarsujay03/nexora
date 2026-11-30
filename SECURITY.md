# Security

Nexora runs as your user and never needs root (only the optional zram setup
in `system/phase0.sh` does). It can freeze and stop processes in your own
desktop session, and nothing else.

## Updates

`nexora update` and the daily `nexora-update.timer` install a release only if:

1. the archive matches its published SHA-256, and
2. its `.sig` verifies with `ssh-keygen -Y verify` against the Nexora release key
   that is compiled into the binary:

```
nexora-release ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEa8+idACwUvfMyXqzV63WXbfh01J8a13agHcTi/Cyyo
```

You can check a download by hand:

```bash
echo 'nexora-release ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEa8+idACwUvfMyXqzV63WXbfh01J8a13agHcTi/Cyyo' > allowed_signers
ssh-keygen -Y verify -f allowed_signers -I nexora-release -n nexora-release \
  -s nexora-1.0.0-x86_64.tar.gz.sig < nexora-1.0.0-x86_64.tar.gz
```

Turn automatic updates off with `auto_update = false` in `~/.config/nexora/nexora.conf`.

## Reporting a vulnerability

Please email **contact@kumarsujay.com** instead of opening a public issue.
You'll get a reply within a few days.
