Primera versión de Ember: un optimizador y debloater de Windows en Rust, sin Electron ni PowerShell, inspirado en [Sparkle](https://github.com/thedogecraft/sparkle).

## Descarga

`ember-…-windows-x64.zip` contiene:
- `ember.exe`, la app, que pide permisos de administrador al abrirse;
- `ember-cli.exe`, la línea de comandos.

No hace falta instalar nada. Descomprime el zip y ejecuta `ember.exe`. Comprueba la descarga con el archivo `.sha256`.

## Qué trae

- 41 tweaks: registro, servicios, plan de energía, apps de la Store, red TCP, hibernación, Edge, OneDrive, telemetría y más. Antes de cada cambio guarda una copia exacta y puedes revertirlo.
- Punto de restauración del sistema antes del primer tweak con riesgo de cada sesión.
- Limpieza de temporales, Windows Update, shaders y volcados.
- Cambio de DNS con medición de latencia real.
- Página con información del sistema.
- La ventana aparece en ~0,4 s y la app usa ~9 MB de RAM.

## Avisos

- Los tweaks marcados como **Peligroso** (Edge, OneDrive, dynamic ticking) piden confirmación. Léelos antes de aplicarlos.
- El ejecutable no está firmado, así que Windows SmartScreen puede avisar la primera vez: «Más información» > «Ejecutar de todas formas».
