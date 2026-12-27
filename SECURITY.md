# Security Policy

## Reporting a vulnerability

Report security and privacy issues privately through GitHub Security Advisories:

https://github.com/pherritelabs/syslounge/security/advisories/new

Please do not open a public issue for a vulnerability, and do not include real agent logs, environment variables, or credentials in your report.

## What counts

SysLounge sits next to secrets and runs locally on your PC, so we treat the following as security issues:

- **Privacy leaks:** prompts, replies, command lines, file contents, credentials, or environment variables other than the four documented session IDs appearing in readings, logs, errors, or the web page.
- **Server boundary bypasses:** listening outside `127.0.0.1`, accepting a foreign `Host`, `Origin`, or `Sec-Fetch-Site`, bypassing the Content Security Policy, or serving files outside the allowed page set.
- **Installer and release integrity:** bypassing SHA-256 verification, unpacking unsafe archive paths, or executing unverified content in `install.sh`.
- **Autostart safety:** overwriting or removing a systemd unit not written by SysLounge, or running privileged commands.
