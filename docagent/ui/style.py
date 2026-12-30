"""Feuille de style et logo."""
from pathlib import Path

import streamlit as st

_HERE = Path(__file__).parent
LOGO = str(_HERE / "logo.svg")
ICON = str(_HERE / "icon.svg")


def inject_css() -> None:
    st.html(_HERE / "style.css")
