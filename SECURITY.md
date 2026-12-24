# Security policy

Only the newest Mineshire and Reeve releases get security fixes.

## Report a vulnerability

Please don't open a public issue. [Report it privately on GitHub](https://github.com/mineshire/core/security/advisories/new) with:

- the Mineshire or Reeve version and your operating system
- what an attacker can do, and what they need first, such as a plugin on the server or a permission on a shared server
- the steps or a small example that shows it
- logs that help, with tokens and addresses removed

We publish the details once a release with the fix is out. Tell us if you want to be credited.

## What counts

- a plugin or a server getting out of Reeve's sandbox, or making Mineshire touch files outside its server folder
- a friend or an AI app doing something its permissions don't allow
- a downloaded or imported file that runs code or writes outside its folder while Mineshire unpacks it
- a download that skips its checksum

A plugin is a program. On the desktop app it runs with your account's rights, so a plugin that harms the computer it was installed on isn't a vulnerability in Mineshire.
