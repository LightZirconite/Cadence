# Cadence pour Claude (plugin `cld-help`)

Plugin de Claude Code et du mode « Code » de Claude Desktop qui relie Claude à Cadence, le suivi
du quota (programme `cld`, voir le README du projet).

- **Alimentation** : à chaque début de session, à chaque tour terminé et toutes les 5 minutes, le
  plugin envoie les jauges de quota que Claude connaît déjà (`$.session.usage()` et, si l'hôte les
  expose, les fenêtres nommées comme « Weekly · Fable ») à `cld ingest-usage`. Rien n'est envoyé
  si rien n'a changé. Aucun identifiant, aucun appel réseau, aucun texte de conversation.
- **`/quota`** : affiche `cld report --format md`, sans appel au modèle.
- **Bouton dans la ligne d'aide** sous la zone de saisie : `▃▅█ 34 % → 91 %` (⚠ si le conseil est
  « danger »). Il ouvre le panneau.
- **Panneau « Cadence »** : jauges et projections, conseil, modes abordables, sessions en cours,
  courbe de la semaine, boutons « Ouvrir Cadence » et « Rafraîchir ».
- **Hook `SessionStart`** : `cld hook session-start` ajoute une ou deux lignes de contexte pour que
  chaque session sache où en est le quota.

Prérequis : `cld` dans `~/.local/bin` (installé par `packaging/install.sh`) ou dans le `PATH`.
Sans lui, le plugin affiche une seule ligne d'explication puis reste silencieux.

Installation (faite par `packaging/install.sh`) :

```
claude plugin marketplace add ~/.local/share/cld-help/claude
claude plugin install cld-help@cadence --scope user
```
