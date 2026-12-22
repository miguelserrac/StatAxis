# Hoja de ruta de StatAxis

Estado de cada función de la versión 0.2.0. `[x]` está hecha y probada; `[ ]` está pendiente y no aparece en la interfaz.

## Etapa 0: preparación

- [x] Versión 0.2.0 en todos los manifiestos
- [x] El flujo de Windows solo se ejecuta con etiquetas `v*` y a mano
- [x] Hoja de ruta

## Etapa 1: peticiones principales

- [x] Inicio limpio (proyecto en blanco, importar, abrir y recientes)
- [x] Proyecto en blanco con tablas creadas a mano y pegado desde Excel
- [x] Tabla editable: celdas, rangos, copiar, pegar, rellenar, deshacer y rehacer
- [x] Formato de proyecto 2: tablas comprimidas dentro del archivo, compatible con v0.1.0
- [x] Autoguardado y recuperación tras un cierre inesperado
- [x] Análisis desactualizados y recálculo con un clic
- [x] Español e inglés sin reiniciar, con prueba de traducciones completas

## Etapa 2: trabajo con datos

- [x] Columnas calculadas con fórmula y autocompletado
- [x] Ordenar, filtrar por varias condiciones, buscar y reemplazar, quitar duplicados
- [x] Dividir y combinar columnas, recodificar, transformar, apilar y desapilar
- [x] Filtro de selección por análisis, con la sintaxis de Statgraphics
- [x] Guardar en la tabla residuos, predichos, leverage y distancia de Cook (`F9`)
- [x] Exportar datos a XLSX y CSV

## Etapa 3: experimento factorial

- [ ] 1. Diseño factorial completo con órdenes aleatorios y comprobación de balance
- [ ] 2. Descriptiva con estadísticos a elegir
- [ ] 3. Histograma con caja y papel probabilístico normal
- [ ] 4. Ajuste de 20 familias de distribuciones
- [ ] 5. Intervalos para media, varianza y desviación con la fórmula sustituida
- [ ] 6. Calculadora de distribuciones
- [ ] 7. ANOVA multifactorial con sumas de cuadrados tipo III
- [ ] 8. Simplificación automática
- [ ] 9. Medias, intervalos LSD e interacciones
- [ ] 10. Residuos, anómalos y transformaciones
- [ ] 11. Homocedasticidad
- [ ] 12. Condiciones óptimas
- [ ] 13. Análisis por mitades
- [ ] 14. Regresión con selección de variables y óptimo cuadrático
- [ ] 15. Comparador de modelos
- [ ] Muestra `experimento_monedas` y prueba de los puntos 1 a 15

## Etapa 4: informes

- [ ] Portada, encabezado, números de página e imágenes
- [ ] Numeración automática editable de tablas y figuras
- [ ] Exportar a Word
- [ ] Copiar tablas y gráficos
- [ ] Contador de palabras
- [ ] Editar gráficos

## Etapa 5: análisis de negocio

- [ ] Tablas dinámicas
- [ ] Constructor libre de gráficos
- [ ] Buscar objetivo y tablas de sensibilidad

## Etapa 6: resto de funciones

- [ ] 1. Comparaciones y tabulación
- [ ] 2. Modelos
- [ ] 3. Calidad
- [ ] 4. Diseño de experimentos
- [ ] 5. Fiabilidad
- [ ] 6. Multivariante
- [ ] 7. Series y econometría
- [ ] 8. Tamaño de muestra y potencia

## Cierre

- [ ] Funciones nuevas en el servidor MCP, con pruebas
- [ ] README y capturas actualizados
