# 0007 – Login, history and model choice

- **Date:** 2026-12-24
- **Type:** feature
- **Status:** done

## Why
The student asked for a login with "Continuer avec Google", a history section, and a way to switch between the free models.

## What changed
- `docagent/accounts.py`, `ui/login.py`: accounts with a password (scrypt, lock after 5 failures), 30-day sessions, Google sign-in with Google Identity Services. The server checks the signed token with `google-auth`.
- `GOOGLE_CLIENT_ID` in `.env` shows the Google button. No client secret is needed.
- `docagent/history.py`, `ui/history.py`: conversations saved per account, with search, rename and delete. An answer that ends after a page reload is saved too.
- `ui/models.py`, `LLMClient.prefer`: the chosen model is tried first, the others stay as backup. The answer names the model that replied.

## Decisions & alternatives
- SQLite rather than a second server: one file, no setup.
- Google Identity Services rather than `st.login`: the student's existing client has an ID but no secret, and the same session cookie then serves both kinds of account.
- A Google account and a password account with the same address stay separate, because password addresses are not verified.
- Documents are shared by all accounts, so each page is read only once with the free quota.
- The session cookie is written by JavaScript, so it cannot be HttpOnly. It is SameSite=Strict and can be revoked.

## How to test / verify
- `python -m pytest tests -q` → 163 passed (fake models, no network).
- The token check is tested with tokens signed for the tests. A full sign-in with a real Google account is still to be done.
