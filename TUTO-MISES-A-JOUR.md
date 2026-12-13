# Publier une mise à jour d'Allcords

Tout est déjà en place : site **https://allcords.com** (Cloudflare), clé de
signature, mise en ligne automatique.

## À chaque nouvelle version

**1.** Ouvre `rust\Cargo.toml` et augmente la version : `3.12.1` → `3.12.2`.

**2.** Dans **PowerShell** (pas l'invite de commandes), lance :
```powershell
cd "<dossier Allcords>"
.\tools\publish.ps1 -Notes "Ce qui change"
```
La commande teste, compile, signe, puis met en ligne sur allcords.com.

C'est fini. D'ici 30 minutes, tout le monde voit le bouton **« Mettre à jour »**
dans Allcords. Un clic : téléchargement, vérification de la signature, redémarrage.
Les comptes et réglages ne sont jamais touchés.

Le bouton **Download** du site (`allcords.com/download`) donne toujours la
dernière version.

## À garder précieusement

- **La clé de signature** : `%USERPROFILE%\.allcords\update-signing-key.txt`.
  Fais-en une copie (clé USB, cloud privé). Ne la partage jamais.
  Sans elle, plus aucune mise à jour possible.

## En cas de souci

- **« Mise en ligne sur Cloudflare impossible »** : l'autorisation a expiré.
  Lance ceci, puis clique sur « Allow » dans la page Cloudflare :
  ```powershell
  cd "<dossier Allcords>\tools\cloudflare"
  npx wrangler login --scopes account:read user:read workers:write workers_scripts:write workers_routes:write zone:read
  ```
- **Personne ne voit le bouton** : ouvre `https://allcords.com/allcords/latest.json`,
  la nouvelle version doit s'y afficher.
- **« Téléchargement suspect bloqué »** dans le navigateur : normal tant que l'exe
  n'a pas de certificat de signature de code (Certum, Microsoft Trusted Signing…).
