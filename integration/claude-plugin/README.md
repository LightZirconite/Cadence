# Cadence for Claude (plugin `cld-help`)

*Version française plus bas.*

Plugin for Claude Code and the "Code" mode of Claude Desktop that connects Claude to Cadence, the
quota tracker (the `cld` program, see the project README).

- **Feeding**: at every session start, every finished turn and every 5 minutes, the plugin sends
  the quota gauges Claude already knows (`$.session.usage()` and, when the host exposes them, the
  named windows such as "Weekly · Fable") to `cld ingest-usage`. Nothing is sent when nothing
  changed. No credentials, no network call, no conversation text.
- **`/quota`**: shows `cld report --format md`, without calling the model.
- **Button in the hint line** under the input box: `▃▅█ 34% → 91%` (⚠ when the advice is
  "danger"). It opens the pane.
- **"Cadence" pane**: gauges and forecasts, advice, affordable modes, running sessions, the week's
  curve, "Open Cadence" and "Refresh" buttons.
- **`SessionStart` hook**: `cld hook session-start` adds one or two lines of context so that each
  session knows where the quota stands.

**Language**: every text follows Cadence's language (`CADENCE_LANG`, then the `lang` key of
`config.toml`, then the system locale: French for a French locale, English otherwise). The plugin
reads it from the `lang` field of the dashboard that `cld` writes.

Requirement: `cld` in `~/.local/bin` (installed by `packaging/install.sh`) or in the `PATH`.
Without it the plugin shows a single line of explanation, then stays silent.

Installation (done by `packaging/install.sh`):

```
claude plugin marketplace add ~/.local/share/cld-help/claude
claude plugin install cld-help@cadence --scope user
```

---

# Version française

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

**Langue** : tous les textes suivent la langue de Cadence (`CADENCE_LANG`, puis la clé `lang` de
`config.toml`, puis la langue du système : français si elle est française, anglais sinon).

Installation (faite par `packaging/install.sh`) :

```
claude plugin marketplace add ~/.local/share/cld-help/claude
claude plugin install cld-help@cadence --scope user
```
