"""Interface, exécutée par streamlit_app.py à chaque affichage."""
import streamlit as st

from docagent.ui import account, compare, documents, history, questions, shell
from docagent.ui.style import ICON, LOGO, inject_css

st.set_page_config(page_title="DocAgent", page_icon=ICON, layout="wide")
inject_css()
st.logo(LOGO, size="medium")

services = shell.load_services()
user = account.current_user(services)


def private(path: str, render, title: str, reason: str):
    return st.Page(account.members_only(render, title, reason, f"/{path}"), title=title, url_path=path)


pages = {
    "questions": st.Page(questions.render, title="Questions", url_path="ask"),
    "documents": private("documents", documents.render, "Documents", "Connectez-vous pour voir et ajouter des documents."),
    "historique": private("history", history.render, "Historique", "Connectez-vous pour garder et retrouver vos conversations."),
    "comparaison": private("compare", compare.render, "Comparaison", "Connectez-vous pour comparer les deux approches."),
}
st.session_state["pages"] = pages
# La page par défaut de Streamlit est toujours à l'adresse « / » : elle ne sert qu'à renvoyer vers /ask.
home = st.Page(lambda: shell.go_to("questions"), title="DocAgent", url_path="home", default=True, visibility="hidden")
current = st.navigation([home, *pages.values()], position="top")
account.menu(services, user)
current.run()
