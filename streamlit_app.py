"""Point d'entrée : streamlit run streamlit_app.py

Streamlit sert l'interface (interface.py). Ce fichier y ajoute les pages /login et /signup et les protections du site.
"""
import streamlit as st

from docagent.accounts import Accounts
from docagent.config import get_settings
from docagent.history import History
from docagent.web.login import LoginPages
from docagent.web.security import middleware

settings = get_settings()
accounts = Accounts(settings.database)
login = LoginPages(accounts, History(settings.database), settings.google_client_id)

app = st.App("interface.py", routes=login.routes(), middleware=middleware(settings, accounts))
