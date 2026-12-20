# Annonce une nouvelle version d'Allcords sur le serveur Discord, par webhook, en anglais :
# un panneau noir avec les nouveautés, la bannière, les liens du site et un ping du rôle des mises à jour.
#
#   .\tools\announce.ps1 -Version 3.13.2 -Notes "First change`nSecond change"
#   -NoPing  : sans mentionner le rôle (par exemple pour remplacer une annonce déjà faite)
#   -Edit    : modifie la dernière annonce au lieu d'en poster une nouvelle (sans nouveau ping)
#
# Notes : une ligne par nouveauté ; chaque ligne devient un point de la liste.
#
# Réglages privés, hors du dépôt (jamais publiés) :
#   %USERPROFILE%\.allcords\update-webhook.txt       l'adresse du webhook Discord
#   %USERPROFILE%\.allcords\update-role.txt          l'identifiant du rôle à mentionner (facultatif)
#   %USERPROFILE%\.allcords\last-announcement.txt    l'identifiant de la dernière annonce (pour -Edit)
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [string]$Notes = "",
    [switch]$NoPing,
    [switch]$Edit
)
$ErrorActionPreference = "Stop"
$settings = Join-Path $env:USERPROFILE ".allcords"
$hookFile = Join-Path $settings "update-webhook.txt"
if (-not (Test-Path $hookFile)) {
    Write-Host "Pas d'annonce Discord : $hookFile est absent."
    return
}
$hook = (Get-Content $hookFile -Raw).Trim()
if ($hook -notmatch '^https://(canary\.|ptb\.)?discord(app)?\.com/api/webhooks/\d+/[\w-]+$') {
    throw "L'adresse du webhook dans $hookFile n'est pas valide."
}
$roleFile = Join-Path $settings "update-role.txt"
$role = if ((Test-Path $roleFile) -and -not $NoPing -and -not $Edit) { (Get-Content $roleFile -Raw).Trim() } else { "" }
if ($role -and $role -notmatch '^\d{17,20}$') { throw "L'identifiant du rôle dans $roleFile n'est pas valide." }
$lastFile = Join-Path $settings "last-announcement.txt"

$site = "https://allcords.com"
# One bullet per line of notes.
$lines = @($Notes -split "`r?`n" | ForEach-Object { $_.Trim().TrimStart('-', '*', '•').Trim() } | Where-Object { $_ })
$changes = if ($lines.Count) { ($lines | ForEach-Object { "▸ $_" }) -join "`n" } else { "▸ Improvements and fixes." }
if ($changes.Length -gt 3000) { $changes = $changes.Substring(0, 3000) + "…" }
$description = @"
## What's new
$changes

**[⬇  Download Allcords $Version]($site/download)**
"@
$ping = if ($role) { "<@&$role>  " } else { "" }
$body = @{
    username         = "Allcords"
    avatar_url       = "$site/img/logo-512.png"
    content          = "$ping**Allcords $Version is out!**  ·  <$site>"
    allowed_mentions = @{ parse = @(); roles = @(if ($role) { $role }) }
    embeds           = @(@{
            author      = @{ name = "ALLCORDS  ·  NEW UPDATE"; url = $site; icon_url = "$site/img/logo-64.png" }
            title       = "Allcords $Version"
            url         = $site
            description = $description
            color       = 0x0A0A0A
            fields      = @(
                @{ name = "Version"; value = "``$Version``"; inline = $true },
                @{ name = "Already installed?"; value = "Click **Update** at the top of Allcords."; inline = $true },
                @{ name = "New here?"; value = "[Get it on allcords.com]($site)"; inline = $true }
            )
            image       = @{ url = "$site/og-banner.png" }
            footer      = @{ text = "Allcords  ·  Signed update  ·  allcords.com"; icon_url = "$site/img/logo-64.png" }
            timestamp   = (Get-Date).ToUniversalTime().ToString("o")
        })
}
$json = $body | ConvertTo-Json -Depth 6
$bytes = [System.Text.Encoding]::UTF8.GetBytes($json)
$type = "application/json; charset=utf-8"
if ($Edit) {
    if (-not (Test-Path $lastFile)) { throw "Aucune annonce précédente à modifier." }
    $id = (Get-Content $lastFile -Raw).Trim()
    if ($id -notmatch '^\d{17,20}$') { throw "Identifiant d'annonce invalide dans $lastFile." }
    Invoke-RestMethod -Uri "$hook/messages/$id" -Method Patch -ContentType $type -Body $bytes | Out-Null
    Write-Host "Annonce modifiée sur Discord pour Allcords $Version."
} else {
    $message = Invoke-RestMethod -Uri "$($hook)?wait=true" -Method Post -ContentType $type -Body $bytes
    if ($message.id) { Set-Content -Path $lastFile -Value $message.id -Encoding ascii }
    Write-Host "Annonce envoyée sur Discord pour Allcords $Version."
}
