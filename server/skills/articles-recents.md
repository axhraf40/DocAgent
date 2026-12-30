---
name: articles-recents
description: Cherche des articles scientifiques récents dans PubMed et présente les plus utiles avec leur lien. À utiliser quand on demande des articles récents, des publications ou une recherche PubMed.
metadata:
  auteur: DocAgent
---

# Articles récents dans PubMed

Pour chercher :
- Utilise un outil PubMed connecté. Traduis le sujet en anglais, en quelques mots-clés médicaux. Garde les plus récents si l'outil permet de trier ou de choisir les dates.
- Demande 5 articles au plus, avec leurs résumés si l'outil le propose. Avec pubmed_search_articles, mets `maxResults` et `summaryCount` à 5 : sans `summaryCount`, il ne donne que des numéros.
- Ne mets dans la recherche aucun nom ni détail qui permet de reconnaître une personne.

Pour répondre :
1. Présente 3 à 5 articles, du plus récent au plus ancien : **titre**, premiers auteurs, année, PMID et lien (https://pubmed.ncbi.nlm.nih.gov/ suivi du PMID).
2. Ajoute une phrase sur ce que dit chaque article, seulement si l'outil a donné son résumé.
3. Termine par cette phrase : « Ces articles viennent de PubMed. Ce ne sont pas les recommandations de vos documents. »

Recopie le titre, les auteurs, l'année et le PMID comme l'outil les a donnés. N'invente jamais un PMID. S'il manque une information, écris « non précisé ». S'il y a moins de 3 articles, donne seulement ceux qui ont été trouvés.

Si aucun résultat de PubMed n'est fourni, ne cite aucun article. Écris : « Je n'ai pas de résultat de PubMed. Vérifiez dans Outils connectés que le serveur pubmed est ajouté et que son outil de recherche est activé. »
