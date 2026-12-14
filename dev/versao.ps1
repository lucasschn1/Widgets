<#
Abre o PR que lança uma versão nova: numa branch nova, a partir da main atualizada, sobe a
`version` do Cargo.toml (e do Cargo.lock), faz o commit, envia a branch e abre o PR. Quando o PR
entra na main, o workflow Release (.github/workflows/release.yml) cria a tag e publica o Release
sozinho: o merge é o lançamento.

    powershell -File dev\versao.ps1 minor            3.25.0 -> 3.26.0 (algo novo)
    powershell -File dev\versao.ps1 patch            3.25.0 -> 3.25.1 (só correções)
    powershell -File dev\versao.ps1 major            3.25.0 -> 4.0.0
    powershell -File dev\versao.ps1 3.26.0           uma versão escolhida
    powershell -File dev\versao.ps1 minor -Simular   mostra o que faria, sem mexer em nada

Para antes de mexer em qualquer coisa se há alterações não commitadas, se a main local tem
commits que não estão no GitHub, se a versão nova já tem tag ou não é maior que a de agora, ou
se nada entrou na main desde a última versão.
#>
param(
    [Parameter(Mandatory = $true, Position = 0)]
    [string]$Parte,
    [switch]$Simular
)

Set-Location (Split-Path $PSScriptRoot -Parent)

# a linha da versão no Cargo.toml (a primeira `version = "..."` do arquivo, a do [package])
$VersionLine = '(?m)^version\s*=\s*"([^"]+)"'

# Roda um programa (git, gh, cargo) e para o script se ele falhar.
function Invoke-Checked([string]$Exe, [string[]]$Arguments) {
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Exe $($Arguments -join ' ') falhou (código $LASTEXITCODE)" }
}

# A versão depois de `Current`: a parte que sobe (major, minor, patch) zera as de depois dela,
# como no versionamento semântico; uma versão escrita por extenso vale como está.
function Get-NextVersion([string]$Current, [string]$Part) {
    if ($Part -match '^\d+\.\d+\.\d+$') { return $Part }
    $n = $Current.Split('.') | ForEach-Object { [int]$_ }
    switch ($Part) {
        'major' { return "$($n[0] + 1).0.0" }
        'minor' { return "$($n[0]).$($n[1] + 1).0" }
        'patch' { return "$($n[0]).$($n[1]).$($n[2] + 1)" }
        default { throw "Use major, minor, patch ou uma versão como 3.26.0 (veio '$Part')." }
    }
}

# Grava um texto em UTF-8 sem BOM (o Cargo.toml e o corpo do PR), mantendo as quebras de linha.
function Write-Utf8([string]$Path, [string]$Text) {
    [IO.File]::WriteAllText($Path, $Text, (New-Object Text.UTF8Encoding $false))
}

# ---------- o que lançar ----------

Invoke-Checked git @('fetch', 'origin', '--tags', '--quiet')

$toml = (git show origin/main:Cargo.toml) -join "`n"
$current = [regex]::Match($toml, $VersionLine).Groups[1].Value
if (-not $current) { throw 'Não achei a version no Cargo.toml da main.' }
$next = Get-NextVersion $current $Parte
if ([version]$next -le [version]$current) { throw "A versão nova ($next) tem de ser maior que a de agora ($current)." }
$branch = "chore/versao-$next"

if (git ls-remote --tags origin "refs/tags/v$next") { throw "A tag v$next já existe no GitHub." }

$lastTag = git describe --tags --abbrev=0 --match 'v*' origin/main
if ($LASTEXITCODE -ne 0) { throw 'Não achei a tag da última versão na main.' }
$changes = @(git log --no-merges --format='- %s' "$lastTag..origin/main")
if ($changes.Count -eq 0) { throw "Nada entrou na main desde a ${lastTag}: não há o que lançar." }

Write-Host "Versão: $current -> $next (branch $branch)"
Write-Host "Desde a ${lastTag}:"
$changes | ForEach-Object { Write-Host "  $_" }

if ($Simular) {
    Write-Host ''
    Write-Host 'Simulação: nada foi alterado.'
    return
}

# ---------- a branch e o commit ----------

if (git status --porcelain) { throw 'Há alterações não commitadas: guarde ou descarte antes de lançar.' }
if (git branch --list $branch) { throw "A branch $branch já existe aqui." }

Invoke-Checked git @('switch', '--quiet', 'main')
Invoke-Checked git @('pull', '--ff-only', '--quiet')
if (git rev-list origin/main..main) { throw 'A main local tem commits que não estão no GitHub.' }
Invoke-Checked git @('switch', '--quiet', '-c', $branch)

$tomlPath = Join-Path (Get-Location) 'Cargo.toml'
$text = [IO.File]::ReadAllText($tomlPath)
$text = ([regex]$VersionLine).Replace($text, "version = `"$next`"", 1)
Write-Utf8 $tomlPath $text
# o Cargo.lock guarda a versão do próprio app: o Release compila com --locked, e sem isto falharia
Invoke-Checked cargo @('update', '--workspace', '--offline', '--quiet')

$changed = @(git diff --name-only)
if (($changed | Sort-Object) -join ',' -ne 'Cargo.lock,Cargo.toml') {
    throw "Esperava mudar só o Cargo.toml e o Cargo.lock, mudou: $($changed -join ', '). Confira na branch $branch."
}

$title = "chore: versão $next"
$messageFile = Join-Path $env:TEMP 'widgets-versao-msg.txt'
Write-Utf8 $messageFile $title
Invoke-Checked git @('commit', '--quiet', '-a', '-F', $messageFile)
Invoke-Checked git @('push', '--quiet', '-u', 'origin', $branch)

# ---------- o PR ----------

$body = @"
Lança a versão $next (a anterior é a $lastTag).

Quando este PR entrar na main, o workflow **Release** cria a tag ``v$next`` e publica o Release
sozinho (com o ``Widgets.exe`` que o botão **Atualizar** do app baixa).

## O que entrou desde a $lastTag

$($changes -join "`n")
"@
$bodyFile = Join-Path $env:TEMP 'widgets-versao-pr.md'
Write-Utf8 $bodyFile $body
Invoke-Checked gh @('pr', 'create', '--base', 'main', '--head', $branch, '--title', $title, '--body-file', $bodyFile)
Remove-Item $messageFile, $bodyFile -ErrorAction SilentlyContinue

Write-Host ''
Write-Host "Pronto. Com o check 'testes' verde, faça o merge: o Release v$next sai sozinho (aba Actions > Release)."
Write-Host "Depois: git switch main; git pull; git branch -d $branch"
