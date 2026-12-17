$ErrorActionPreference = 'Stop'
$localeDir = Join-Path (Get-Location) 'src\locales'
if (-not (Test-Path (Join-Path $localeDir 'ar.ts'))) { throw 'Run this script from the launcher directory containing package.json and src\locales.' }
$utf8 = New-Object System.Text.UTF8Encoding($false)
$translations = @{
    'ar' = @('2KzYsdin2YHZitiq', '2KzYsdin2YHZitiqINio2KfYsdivINio2YTZhdiz2KfYqiDYstix2YLYp9ihINmH2KfYr9im2Kk=')
    'de' = @('R3JhcGhpdA==', 'S8O8aGxlcyBHcmFwaGl0IG1pdCBkZXplbnRlbiBibGF1ZW4gQWt6ZW50ZW4=')
    'es' = @('R3JhZml0bw==', 'R3JhZml0byBmcsOtbyBjb24gZGlzY3JldG9zIGFjZW50b3MgYXp1bGVz')
    'fr' = @('R3JhcGhpdGU=', 'R3JhcGhpdGUgZnJvaWQgYXZlYyBkZSBzdWJ0aWxlcyB0b3VjaGVzIGRlIGJsZXU=')
    'it' = @('R3JhZml0ZQ==', 'R3JhZml0ZSBmcmVkZG8gY29uIHNvYnJpIGFjY2VudGkgYmx1')
    'ko' = @('7Z2R7Jew', '7KCI7KCc65CcIO2MjOuegOyDiSDtj6zsnbjtirjqsIAg7J6I64qUIOywqOqwgOyatCDtnZHsl7Dsg4k=')
    'pl' = @('R3JhZml0', 'Q2jFgm9kbnkgZ3JhZml0IHogc3VidGVsbnltaSBuaWViaWVza2ltaSBha2NlbnRhbWk=')
    'pt-BR' = @('R3JhZml0ZQ==', 'R3JhZml0ZSBmcmlvIGNvbSBkaXNjcmV0b3MgZGV0YWxoZXMgZW0gYXp1bA==')
    'ru' = @('0JPRgNCw0YTQuNGC', '0KXQvtC70L7QtNC90YvQuSDQs9GA0LDRhNC40YIg0YHQviDRgdC00LXRgNC20LDQvdC90YvQvNC4INGB0LjQvdC40LzQuCDQsNC60YbQtdC90YLQsNC80Lg=')
    'tr' = @('R3JhZml0', 'U2FkZSBtYXZpIHZ1cmd1bGFyYSBzYWhpcCBzb8SfdWsgZ3JhZml0IHRvbnU=')
    'zh-CN' = @('55+z5aKo', '5Ya36LCD55+z5aKo6Imy77yM5pCt6YWN5YWL5Yi255qE6JOd6Imy54K557yA')
    'zh-TW' = @('55+z5aKo', '5Ya36Kq/55+z5aKo6Imy77yM5pCt6YWN5YWn5paC55qE6JeN6Imy6bue57a0')
}
$key1 = 'Graphite'
$key2 = 'Cool graphite with restrained blue accents'
foreach ($locale in $translations.Keys) {
    $path = Join-Path $localeDir ($locale + '.ts')
    if (-not (Test-Path $path)) { throw ('Missing locale file: ' + $path) }
    $content = [System.IO.File]::ReadAllText($path)
    $values = @([System.Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($translations[$locale][0])), [System.Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($translations[$locale][1])))
    $pairs = @(@($key1, $values[0]), @($key2, $values[1]))
    $missing = @()
    foreach ($pair in $pairs) {
        $pattern = '(?m)^\s*' + [regex]::Escape((ConvertTo-Json -InputObject $pair[0] -Compress)) + '\s*:'
        if ($content -notmatch $pattern) {
            $k = ConvertTo-Json -InputObject $pair[0] -Compress
            $v = ConvertTo-Json -InputObject $pair[1] -Compress
            $missing += ('  ' + $k + ': ' + $v + ',')
        }
    }
    if ($missing.Count -eq 0) { Write-Host ('Already complete: ' + $locale + '.ts'); continue }
    $match = [regex]::Match($content, 'export default\s*\{')
    if (-not $match.Success) { throw ('Could not find export default object in ' + $path) }
    $backup = $path + '.pre-graphite.bak'
    if (-not (Test-Path $backup)) { [System.IO.File]::Copy($path, $backup) }
    $insertAt = $match.Index + $match.Length
    $content = $content.Insert($insertAt, "`r`n" + ($missing -join "`r`n"))
    [System.IO.File]::WriteAllText($path, $content, $utf8)
    Write-Host ('Updated ' + $locale + '.ts')
}
Write-Host 'Done. Run pnpm test.' -ForegroundColor Green
