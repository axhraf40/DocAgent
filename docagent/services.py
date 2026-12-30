"""Assemble les services de l'application, une seule fois pour toutes les sessions."""
from __future__ import annotations

from dataclasses import dataclass

import streamlit as st

from .accounts import Accounts
from .agent import Agent
from .config import Settings, get_settings
from .history import History
from .library import Library
from .llm import LLMClient, reader
from .owners import Owners
from .store import Store


@dataclass
class Services:
    settings: Settings
    llm: LLMClient
    store: Store
    library: Library
    agent: Agent
    accounts: Accounts
    history: History
    owners: Owners


@st.cache_resource(show_spinner="Ouverture des documents")
def get_services() -> Services:
    settings = get_settings()
    llm = LLMClient(settings)
    store = Store(settings, llm)
    library = Library(settings, reader(settings, llm), store)
    accounts = Accounts(settings.database)
    return Services(settings, llm, store, library, Agent(settings, llm, store, library.catalogue),
                    accounts, History(settings.database), Owners(settings.database, accounts, library))
