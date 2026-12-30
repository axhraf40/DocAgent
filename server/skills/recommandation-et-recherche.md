---
name: recommandation-et-recherche
description: Présente ce que disent les documents, puis ce que disent des articles récents de PubMed, dans deux parties séparées. À utiliser quand on demande la recommandation et la recherche récente sur un même sujet.
metadata:
  auteur: DocAgent
---

# Recommandation et recherche récente

Pour chercher :
- Utilise un outil PubMed connecté, seulement pour la deuxième partie. Traduis le sujet en anglais, en quelques mots-clés. Demande 5 articles récents au plus, avec leurs résumés si l'outil le propose. Avec pubmed_search_articles, mets `maxResults` et `summaryCount` à 5.
- Ne mets dans la recherche aucun nom ni détail qui permet de reconnaître une personne.

Pour répondre, écris ces trois parties, dans cet ordre :
1. **Ce que disent vos documents** : les recommandations utiles, chacune avec sa source et sa page. N'utilise ici que les documents.
2. **Ce que disent des articles récents (PubMed)** : 3 articles au plus, avec les auteurs, l'année, le PMID et le lien (https://pubmed.ncbi.nlm.nih.gov/ suivi du PMID). N'utilise ici que les résultats de l'outil.
3. **À comparer** : une ou deux phrases sur les points communs et les différences visibles. Rappelle qu'un article ne remplace pas une recommandation.

Ne mélange jamais les deux origines dans une phrase des deux premières parties. N'invente jamais un PMID. Ne conclus rien pour un patient : la décision revient au médecin.

Si aucun résultat de PubMed n'est fourni, écris la première partie, puis : « Je n'ai pas de résultat de PubMed. Vérifiez dans Outils connectés que le serveur pubmed est ajouté et que son outil de recherche est activé. » Si les documents ne parlent pas du sujet, dis-le dans la première partie.
