# 0005 – Any health document, not only diabetes and cardiovascular risk

- **Date:** 2026-12-24
- **Type:** feature
- **Status:** done

## Why
The student wants DocAgent to work for health documents in general: any document a user adds, with its
source, must be handled like the HAS corpus.

## What changed
- `prompts.py`, `ingestion.py`: no mention of diabetes or cardiovascular risk. Page summaries are written in
  French whatever the language of the page.
- The planner receives the title and language of the documents (40 at most) and adds a query in the language
  of a document that is not in French.
- Source of an added document: title, publisher and date are read by the vision model on page 1, shown as
  "à vérifier", and can be corrected with the "Source" button (title, publisher, date, link).
- `library.py`: language detection (French, English, Spanish); `store.py`: search results follow a renamed
  document.
- Interface: "Vos documents de santé"; the upload field comes first and accepts images; the HAS corpus is
  now an example set.

## Decisions & alternatives
- The source is asked for on page 1 only, inside the reading that already takes place: no extra request.
- The app does not check that a document is about health or that its source is reliable: the user decides.
- The HAS corpus and its 56 questions stay as the test set. Existing measures concern that set only.

## How to test / verify
- `python -m pytest tests -q` → 90 passed (fake models, no network).
- Existing data is kept: documents already added need no new reading.

## Next steps
- Measure other subjects and languages with real models.
