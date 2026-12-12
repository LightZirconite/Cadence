# Cadence

*Cadence tracks your Claude subscription quota on Linux and macOS and forecasts where the week
will end (native Qt 6 app, background collector, Claude Code plugin). The interface is in French.*

![Cadence, écran « Aujourd'hui » (données de démonstration)](docs/screenshots/on_track-overview-dark-1280x800.png)

Projet indépendant, sans lien avec Anthropic. Tout reste sur votre machine : aucun identifiant
n'est lu, aucun point d'accès d'Anthropic n'est appelé (voir « Ce qui est collecté »).

Cadence suit votre quota Claude et prévoit où la semaine va se terminer. Application native pour
Linux (Qt 6 / KDE Plasma) et macOS, service léger en arrière-plan, plugin pour Claude Code et pour
l'onglet Code de Claude Desktop. Identifiant technique du projet : `cld-help`.

Ce qu'il répond :

1. Où la semaine va-t-elle finir, par compteur (tous modèles, Fable…), avec une fourchette honnête ?
2. À quelle vitesse puis-je aller maintenant : budget du jour, modèle et niveau d'effort abordables.
3. Qui consomme le quota en ce moment (une flotte d'agents peut en brûler 30 points en 15 minutes).
4. Mon forfait est-il le bon (garder, descendre, monter) ?
5. Des statistiques détaillées, que Claude ne conserve presque pas lui-même.

## Installation

Prérequis : Linux ou macOS, Rust, CMake, Ninja, Qt 6.8 ou plus, et la commande `claude` pour le
plugin. Sur macOS : `brew install qtbase qtdeclarative cmake ninja` et Rust via <https://rustup.rs>.

```
git clone https://github.com/LightZirconite/Cadence.git
cd Cadence
packaging/install.sh --dry-run    # affiche chaque action sans rien faire
packaging/install.sh
```

Le script compile, puis installe sous `~/.local` et `~/.config` (jamais de sudo) : les binaires
`cld` et `cld-help`, le lanceur « Cadence » et ses icônes, le service systemd utilisateur
(`cld daemon`), le démarrage automatique de l'icône de zone de notification (`cld-help --tray`) et
le plugin Claude. Il importe ensuite l'historique et lance un premier calcul. Il est rejouable sans
risque. Options : `--skip-build`, `--no-plugin`, `--no-service`, `--no-autostart`.

Dans Claude, tapez `/reload-plugins` (ou relancez la session) pour activer le plugin.

### Sur macOS

Le même script fait l'installation, toujours sans sudo :

| Quoi | Où |
|---|---|
| Application | `~/Applications/Cadence.app` (Launchpad, Spotlight), et `~/.local/bin/cld-help` qui la lance |
| Collecteur `cld daemon` | agent launchd `~/Library/LaunchAgents/io.github.lightzirconite.cld-help.plist` |
| Icône de la barre des menus | agent `io.github.lightzirconite.cld-help.tray.plist`, actif à la prochaine ouverture de session |
| `cld`, données, plugin | comme sous Linux (`~/.local/bin`, `~/.local/share/cld-help`, …) |

L'historique de Claude Desktop est lu dans `~/Library/Application Support/Claude`. Les
notifications passent par le Centre de notifications (`osascript`). Il faut donc autoriser les
notifications de « Éditeur de script » dans Réglages Système > Notifications.

## Désinstallation

```
packaging/uninstall.sh --dry-run
packaging/uninstall.sh            # garde la base, la configuration et l'état
packaging/uninstall.sh --purge    # supprime aussi la base (demande confirmation ; --yes pour l'éviter)
```

Les archives de l'ancien outil (`~/.local/share/cld-help/archive/`) ne sont jamais supprimées.

### Retirer l'ancien outil « forecast »

```
packaging/remove-old-forecast.sh           # simulation par défaut
packaging/remove-old-forecast.sh --apply   # archive, puis supprime
```

Avec `--apply`, tout ce qui sera touché est d'abord archivé dans
`~/.local/share/cld-help/archive/old-forecast-<date>.tar.gz`, puis le script utilise les commandes
officielles (`claude plugin uninstall forecast@local-mods`, `claude plugin marketplace remove
local-mods`) et nettoie ce qu'elles laissent, avec une copie `.bak-forecast-<date>` à côté de chaque
fichier édité. Il ne touche pas à `~/.local/bin/__pycache__/`.

## Utilisation

| Commande | Effet |
|---|---|
| `cld-help` | ouvre l'application (`--tray` : démarre dans la zone de notification) |
| `cld status` | trois lignes : où vous en êtes et où vous allez |
| `cld report` | le rapport complet (ce que montre `/quota`) |
| `cld statusline` | une ligne, par exemple `sem 34 % → 91 % · Fable 61 % · reset 6 j 23 h` |
| `cld doctor` | diagnostic : sources vues, fraîcheur, service, base, plugin |
| `cld refresh` | recalcule maintenant |
| `/quota` (dans Claude) | affiche le rapport, sans appel au modèle |

Dans Claude, le plugin ajoute aussi un bouton `▃▅█ 34 % → 91 %` sous la zone de saisie (⚠ quand le
conseil est « danger »), qui ouvre le panneau « Cadence » : jauges et projections, conseil, modes
abordables, sessions en cours, courbe de la semaine. À chaque démarrage de session, une ou deux
lignes de contexte indiquent à Claude où en est le quota (désactivable : `inform_claude = false`).

## Où sont les données

| Quoi | Où |
|---|---|
| Base SQLite | `~/.local/share/cld-help/cld.db` |
| Instantané du tableau de bord, journaux | `~/.local/state/cld-help/` |
| Configuration | `~/.config/cld-help/config.toml` |
| Plugin Claude (copie installée) | `~/.local/share/cld-help/claude` |
| Archives de l'ancien outil | `~/.local/share/cld-help/archive/` |

Les variables `CLD_HELP_DATA_DIR`, `CLD_HELP_STATE_DIR` et `CLD_HELP_CONFIG_DIR` déplacent ces
dossiers.

## Ce qui est collecté, et ce qui ne l'est jamais

Collecté (en local uniquement) : des compteurs et des dates. Nombre de jetons par requête, modèle,
niveau d'effort, durée, chemin du projet, titre de session, et les mesures de quota que Claude
affiche lui-même (pourcentage et heure de remise à zéro).

Jamais : aucun prompt, aucune réponse, aucune entrée ou sortie d'outil n'est stocké. Les fichiers
d'identifiants de Claude (`~/.claude/.credentials.json` et équivalents, jetons, cookies) ne sont
jamais lus. Cadence n'appelle aucun point d'accès d'Anthropic et n'envoie rien hors de la machine
(le service systemd est d'ailleurs limité aux sockets locaux). Les journaux ne contiennent ni
contenu de fichier, ni adresse e-mail, ni identifiant de compte.

Les mesures viennent des surfaces de Claude lui-même : le plugin (qui lit l'état de quota que
Claude connaît déjà et, quand l'hôte les expose, les compteurs nommés comme « Weekly · Fable »),
l'historique que Claude Desktop écrit, le cache de `/usage`, et les transcriptions de
`~/.claude/projects`.

## Périmètre : Claude Desktop uniquement

Par défaut Cadence ne compte que Claude Desktop (`scope_entrypoints = ["claude-desktop"]` dans
`config.toml`) : les transcriptions du terminal (`cli`), de VS Code et du SDK sont ignorées, de même
que les envois du module venant d'une autre surface. Le compte (organisation) est celui de Desktop
(dossier `claude-code-sessions`) ; `~/.claude.json`, le cache `/usage`, la ligne d'état et
`claude-switch`, qui décrivent le compte du terminal, ne sont plus lus. Le forfait se règle avec
`plan = "ultra"` (ou `max`, `pro`). Une liste vide compte toutes les surfaces.

## Comment fonctionne la prévision

- Les transcriptions donnent le coût local heure par heure ; un taux d'échange (points de quota par
  dollar d'usage) est ajusté sur vos propres mesures, par famille de modèles.
- La prévision compare la semaine en cours à vos semaines passées les plus semblables (rythme
  jusqu'ici, jour de la semaine, type de semaine) et en tire une fourchette : médiane et bornes à
  10 % et 90 %, plus la probabilité d'atteindre 100 % avant la remise à zéro. Plus il y a
  d'historique, plus elle s'affine ; `cld backtest` mesure sa précision sur vos données.
- Elle tient compte de ta façon de piloter : si tu finis presque toutes tes semaines entre 85 et
  100 %, un compteur déjà haut fait baisser la suite prévue (tu ralentis), un compteur bas la fait
  monter. Une date « 100 % atteint » n'est donnée que si c'est plus probable que non.
- Elle sait que tu rattrapes : si tu marques des jours « absent » mais que tes semaines finissent
  quand même près de la limite, la prévision ne retire qu'une partie de ces jours.
- Les relevés périmés sont écartés : une session Claude inactive qui renvoie une vieille valeur, ou
  un relevé d'un autre compte (heure de reset différente), ne compte jamais comme une remise à zéro.
- Un reset déclenché à la main est suivi : le compteur repart de la nouvelle valeur dès qu'un
  deuxième relevé le confirme, et ce qui était consommé avant reste dans le total de la semaine.
- Le consommé hors de cette machine (web, mobile, autre poste) apparaît comme « non local » : il
  est vu dans le compteur, jamais dans les transcriptions.
- Les points affichés par session ou par projet sont des estimations (coût local × taux ajusté).

## Les resets offerts par Claude

Claude offre parfois un reset à déclencher toi-même (dans Claude : Réglages > Utilisation, « Reset
for free ») : un reset hebdomadaire remet tout le compteur à zéro, un reset Fable rend seulement ce
qui a été dépensé sur Fable. Le reset de la semaine, lui, ne bouge pas. Claude n'indique nulle
part combien tu en as : déclare-les dans Réglages > « Resets en réserve », ou en ligne de commande :

```
cld api reset-add --kind fable --expires 2026-12-20 --count 2
cld api reset-add --kind weekly
cld api reset-list
cld api reset-use ID          # si Cadence ne l'a pas vu ; reset-remove ID pour le retirer
```

Cadence dit alors quoi en faire : l'utiliser maintenant (compteur à 100 %, ou reset qui expire
dans les heures qui viennent), avant son expiration, ou le garder.

Tu peux aussi choisir le jour où tu comptes l'utiliser, comme pour « à fond » et « absent » :
bouton ↻ sur le jour, dans le plan de la semaine (ou `cld api reset-plan ID --date 2026-12-12`,
`--clear` pour l'annuler). Le plan s'adapte : avant ce jour tu peux tout dépenser jusqu'à 100 %,
puis le compteur repart de zéro. Cadence chiffre ce que le reset rapporte ce jour-là (« jusqu'à
+60 pts »), ce qui est perdu s'il est placé trop tôt (compteur encore bas) ou trop tard (plus le
temps de consommer ce qu'il rend), et propose un meilleur jour quand il y en a un. Quand le compteur montre qu'un
reset a été utilisé, il est retiré tout seul de la réserve et le budget des jours restants repart
de la nouvelle valeur.

## Déclarer des vacances ou une semaine chargée

Le type de semaine (cours, vacances, absence) est détecté automatiquement, et vous pouvez le
forcer avec le calendrier. Les dates sont des secondes Unix :

```
cld api calendar-add --from "$(date -d 2026-12-19 +%s)" --to "$(date -d 2027-01-04 +%s)" \
    --regime free --label "Vacances de Noël"
cld api calendar-list
cld api calendar-remove ID
```

Régimes : `busy` (semaine de cours), `free` (vacances), `away` (absence). Les mêmes réglages sont
dans l'application.

## En cas de problème

```
cld doctor
```

indique ce qui manque : service arrêté, aucune source de quota récente, plugin non installé,
import initial en cours. Quelques cas courants :

- **Pas de mesure récente** : ouvrez une session Claude (le plugin pousse les jauges) ou l'onglet
  `/usage` ; Claude Desktop ouvert écrit aussi son historique toutes les 15 minutes.
- **Le bouton ou `/quota` n'apparaît pas dans Claude** : `claude plugin list` doit montrer
  `cld-help@cadence`, puis `/reload-plugins`. Les mods sont une fonction expérimentale que
  Anthropic peut désactiver.
- **Le service ne démarre pas** : `systemctl --user status cld-help` et
  `journalctl --user -u cld-help -n 50`. Sur macOS : `launchctl print
  gui/$(id -u)/io.github.lightzirconite.cld-help` et `~/.local/state/cld-help/launchd.err.log`.
- **Compteur Fable « non mesuré »** : seul le module Claude peut le lire (carte d'usage de Claude).
  `cld doctor` dit depuis quand il manque et pourquoi ; en général `/reload-plugins` ou une nouvelle
  session suffit. Tant qu'il manque, Cadence ne conseille pas un mode Fable sur un compte utilisé
  surtout hors de cette machine.

## Pour les développeurs

Dépôt : `crates/cld-engine` (prévision, fonction pure), `crates/cld-core` (binaire `cld` : stockage,
ingestion, service, API JSON), `app/` (application Qt/QML), `integration/` (plugin Claude),
`packaging/` (installation, service, lanceur, icônes), `fixtures/` (données de démonstration,
synthétiques), `docs/` (spécifications ; les notes `docs/research/` auxquelles elles renvoient ont
été prises sur la machine de l'auteur et ne sont pas publiées).

La CI (`.github/workflows/ci.yml`) lance les tests sous Linux et macOS. Sur un Mac de GitHub, elle
fait aussi une vraie installation, avec l'agent launchd, une réinstallation puis la désinstallation.

```
cargo test --workspace                     # moteur et collecteur
python3 fixtures/gen.py                    # régénère les fixtures après un changement de contrat
tools/screenshot.sh /tmp/a.png overview -f fixtures/on_track   # une capture, sans toucher au bureau
```

Tests du plugin et des scripts, sans rien installer :

```
integration/dev/typecheck.sh               # tsc contre les typings des mods
claude plugin test integration/claude-plugin
claude plugin validate integration/claude-plugin
claude plugin validate integration        # le marketplace
integration/dev/test-scripts.sh            # scripts shell contre un faux cld
```

## Licence

MIT, voir [LICENSE](LICENSE). Les contributions sont les bienvenues.
