# Security

## Reporting a problem

Please do not open a public issue. Use [Report a vulnerability](https://github.com/UncleTioma/echo-aide/security/advisories/new): only the maintainer sees it.

Say which version it is, what an attacker needs and what they get, and how to repeat it. Leave out real keys and private data.

Echo is maintained by one person in their free time, so there is no guaranteed answer time. You will be named in the release notes if you want to be.

Fixes go into the newest version only. Echo offers it by itself.

## What matters most

- Getting at AI keys or sign-ins (kept in Windows Credential Manager), chats, recordings or the clipboard history.
- Making Echo run a command, or change files, without the confirmation it should ask for. That includes text from a web page, a document or an AI answer.
- Making the updater install a file that is not a published release.
- Data that goes to an online service although the user did not ask for it.

## Known limits

- Another program running under the same Windows account can read what that account can read, Echo's data included.
- The release files are not signed with a certificate yet, so Windows SmartScreen may warn about them. The SHA-256 of every file is on its release page.
- Hiding names and numbers before a request to a cloud AI is a best effort, not a guarantee.
