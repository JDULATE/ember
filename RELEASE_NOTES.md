## Novedades de la 0.2.0

- **Perfiles:** «Mínimo», «Juegos» y «Privacidad» aplican varios tweaks de una vez, después de enseñarte la lista. Puedes exportar lo que tienes aplicado a un archivo e importarlo en otro PC.
- **Revertir todo:** deshace de una vez todos los tweaks que Ember aplicó.
- **Inicio de Windows:** enciende y apaga los programas que arrancan con Windows, como el Administrador de tareas, sin borrar nada.
- **Instalar programas:** 32 programas populares (navegadores, Steam, Discord, VLC, 7-Zip…) instalados con winget desde su fuente oficial.
- **11 tweaks nuevos (52 en total):**
  - Anuncios del menú Inicio y de Configuración.
  - Tareas programadas de telemetría.
  - Que Windows Update no instale drivers.
  - No compartir actualizaciones con otros PC.
  - Prioridad multimedia para juegos.
  - Algoritmo de Nagle, en todos los adaptadores.
  - Efectos visuales para rendimiento.
  - Limitación de energía.
  - Suspensión selectiva de USB.
  - NVIDIA: máximo rendimiento.
  - NVIDIA: modo de baja latencia.
- Los ajustes de NVIDIA se cambian con NVAPI, la interfaz del propio driver, sin el panel de control ni programas aparte. Si no hay una gráfica NVIDIA, los perfiles se los saltan.
- Verificado con permisos de administrador en un PC real: cada tweak nuevo se aplicó y se revirtió, y el sistema quedó exactamente como estaba.

## Novedades de la 0.1.1

- **Hibernación:** si ya estaba desactivada, revertir el tweak ya no la activa. Los comandos del sistema pueden comprobar en el registro si su cambio ya estaba hecho; en ese caso Ember no los ejecuta y no los deshace al revertir.
- **Red TCP:** se quita el ajuste de ventana inicial (`icw`), que Windows 11 26H2 rechaza.
- Verificado con permisos de administrador en un PC real: red, hibernación, dynamic ticking, telemetría, quitar y reinstalar las apps de Bing, y crear un punto de restauración.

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
