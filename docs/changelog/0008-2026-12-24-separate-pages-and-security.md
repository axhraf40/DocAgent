# 0008 – Separate pages, visitor questions and site security

- **Date:** 2026-12-24
- **Type:** feature
- **Status:** done

## Why
The student asked for real addresses (/login, /ask, ...), three questions before a login is required, and stronger security so that nobody can reuse another person's cookie.

## What changed
- `streamlit_app.py` starts the server with `st.App`; the interface moved to `interface.py`.
- `docagent/web/`: `/login` and `/signup` are plain HTML pages outside Streamlit. The server sets the session cookie as HttpOnly, renews it at each login and ties it to the browser. Sessions end after 12 idle hours or 7 days.
- Security headers with the `secure` library (https://github.com/TypeError/secure), exact-origin websocket, CSRF and host checks, attempt limits per account and per IP.
- Visitors ask 3 questions; their conversation moves to the account they open.
- `docagent/owners.py`: only the account that added a document, or the administrator (first account), can delete it.
- The site listens on http://localhost:3000, only on this computer.

## Decisions & alternatives
- Streamlit-Authenticator was rejected: DocAgent already has its accounts.
- Attacks were tried against the running app and 9 weaknesses were fixed.

## Remaining limits
- Browsers do not separate cookies by port: over plain HTTP another local server could receive the cookie. HTTPS on its own domain solves this.
- Sign-up reveals whether an address already has an account. Clearing cookies gives a visitor 3 new questions.
- Sign-in with a real Google account is still to be tried.

## How to test / verify
- `python -m pytest tests -q` → 245 passed (fake models, no network).
