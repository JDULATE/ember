# Ember

Optimizador y debloater de Windows escrito 100 % en Rust: sin Electron, sin webview y, para los tweaks nativos, sin PowerShell.

Ember es una reescritura inspirada en [Sparkle](https://github.com/thedogecraft/sparkle) (GPL-3.0). Los tweaks parten del trabajo de ese proyecto; ver [NOTICE](NOTICE).

## Por qué

| | Sparkle (Electron) | Ember (Rust) |
|---|---|---|
| Arranque | 1-3 s | instantáneo |
| RAM | 150-300 MB | < 30 MB |
| Aplicar un tweak de registro | 300-800 ms (arranca `powershell.exe`) | microsegundos (API Win32 directa) |

## Estado

Fase 1: tweaks de registro nativos, con copia de seguridad y reversión exacta del valor previo.

## Licencia

GPL-3.0-only. Ver [LICENSE](LICENSE).
