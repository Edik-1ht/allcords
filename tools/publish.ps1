# Publie une nouvelle version d'Allcords : les utilisateurs voient le bouton
# « Mettre à jour » dans la barre du haut et se mettent à jour en un clic.
#
# Première fois seulement :
#   .\tools\publish.ps1 -Init github:TonPseudo/allcords-releases
#
# À chaque nouvelle version (après avoir augmenté "version" dans rust\Cargo.toml) :
#   .\tools\publish.ps1 -Notes "Ce qui change dans cette version" -NotesEn "What changes`nOne line per change"
param(
    [string]$Init,
    [string]$Notes = "",
    # Nouveautés en anglais (une ligne par nouveauté) : elles vont dans l'annonce Discord
    # et dans latest.json, où le canal Telegram les lit.
    [string]$NotesEn = "",
    # Dossier de ton site sur le PC : les fichiers y sont copiés au bon endroit.
    [string]$Site
)
# "Continue" : cargo écrit sa progression sur stderr, ce qui n'est pas une erreur.
# Les échecs sont détectés avec $LASTEXITCODE.
$ErrorActionPreference = "Continue"
$root = Split-Path $PSScriptRoot -Parent
$rust = Join-Path $root "rust"
$tool = Join-Path $rust "target\release\allcords-publish.exe"

Push-Location $rust
try {
    if ($Init) {
        cargo build --release --bin allcords-publish
        if ($LASTEXITCODE) { throw "Compilation impossible." }
        & $tool init $Init
        if ($LASTEXITCODE) { throw "Initialisation impossible." }
        Write-Host "Prêt. Augmente la version dans rust\Cargo.toml puis lance : .\tools\publish.ps1 -Notes `"...`""
        return
    }

    # Published exes must not contain the local user folder (Rust embeds dependency
    # paths for its error messages): it is replaced by "~".
    $env:RUSTFLAGS = "--remap-path-prefix=$($env:USERPROFILE)=~"
    cargo test --release
    if ($LASTEXITCODE) { throw "Les tests échouent : rien n'est publié." }
    cargo build --release
    if ($LASTEXITCODE) { throw "Compilation impossible." }
    if ($NotesEn) { & $tool release $Notes --en $NotesEn } else { & $tool release $Notes }
    if ($LASTEXITCODE) { throw "Signature impossible." }

    $version = (& $tool version).Trim()
    $out = Join-Path $root "release\$version"
    $source = (Get-Content (Join-Path $rust "update-source.txt") -Raw).Trim()
    # Par défaut, le dossier du site est allcords-site, à côté de rust\.
    if (-not $Site -and (Test-Path (Join-Path $root "allcords-site"))) { $Site = Join-Path $root "allcords-site" }

    if ($Site) {
        # Copie dans le dossier du site (allcords.com) : allcords\<version>\Allcords.exe
        # puis allcords\latest.json, qui annonce la nouvelle version.
        $dest = Join-Path $Site "allcords\$version"
        New-Item -ItemType Directory -Force $dest | Out-Null
        Copy-Item "$out\Allcords.exe" "$dest\Allcords.exe" -Force
        Copy-Item "$out\latest.json" (Join-Path $Site "allcords\latest.json") -Force
        # Le bouton « Download » du site (/download) mène toujours à la dernière version.
        $redirects = Join-Path $Site "_redirects"
        $lines = @()
        if (Test-Path $redirects) { $lines = @(Get-Content $redirects | Where-Object { $_ -notmatch '^/download\s' }) }
        $lines = @("/download  /allcords/$version/Allcords.exe  302") + $lines
        [System.IO.File]::WriteAllLines($redirects, [string[]]$lines)
        Write-Host "Allcords $version est copié dans $Site\allcords."
        # Mise en ligne sur allcords.com (Cloudflare) avec Wrangler.
        $cloudflare = Join-Path $PSScriptRoot "cloudflare"
        if (Test-Path (Join-Path $cloudflare "wrangler.jsonc")) {
            Push-Location $cloudflare
            try {
                $env:WRANGLER_HIDE_BANNER = "true"
                npx -y wrangler@4 deploy
                if ($LASTEXITCODE) { throw "Mise en ligne sur Cloudflare impossible (relance : npx wrangler login dans tools\cloudflare)." }
            } finally {
                Pop-Location
            }
            # Contrôle final : télécharge la version en ligne et vérifie sa signature,
            # exactement comme l'app le fera chez les utilisateurs.
            & $tool check $version
            if ($LASTEXITCODE) { throw "La version en ligne ne passe pas la vérification." }
            Write-Host "Allcords $version est en ligne sur allcords.com. Les utilisateurs verront le bouton d'ici 30 minutes."
            # Annonce sur le serveur Discord (panneau noir + ping du rôle des mises à jour).
            # Un échec ici ne défait pas la publication.
            try { & (Join-Path $PSScriptRoot "announce.ps1") -Version $version -Notes $(if ($NotesEn) { $NotesEn } else { $Notes }) }
            catch { Write-Warning "Annonce Discord non envoyée : $($_.Exception.Message)" }
        } else {
            Write-Host "Dernière étape : mets en ligne le dossier $Site."
        }
    } elseif ($source -like "github:*" -and (Get-Command gh -ErrorAction SilentlyContinue)) {
        $repo = $source.Substring(7)
        gh release create "v$version" "$out\Allcords.exe" "$out\latest.json" --repo $repo --title "Allcords $version" --notes $Notes
        if ($LASTEXITCODE) { throw "Envoi sur GitHub impossible." }
        Write-Host "Allcords $version est publié. Les utilisateurs le verront d'ici 30 minutes."
    } else {
        Write-Host "Version $version prête dans $out"
        Write-Host "Envoie Allcords.exe et latest.json à l'endroit de publication ($source)."
    }
} finally {
    Pop-Location
}
