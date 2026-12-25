# Hoja de ruta de StatAxis

`[x]` está hecha y probada; `[ ]` está pendiente y no aparece en la interfaz.

# Versión 0.3.0

## Etapa 0: preparación y repaso

- [x] Versión 0.3.0 en todos los manifiestos
- [x] Repaso en la interfaz de los flujos principales: proyecto en blanco, edición y pegado, experimento de las monedas, informe con Word y cambio de idioma
- [x] Fallos corregidos en el repaso:
  - [x] Tras escribir una fila con Tab, Intro vuelve a la columna en la que se empezó
  - [x] Las columnas guardadas con `F9` ya no se proponen como respuesta ni como factores de otros análisis
  - [x] El orden de ejecución ya no se propone como variable explicativa si hay otra
  - [x] Los bloques del informe cambian de idioma sin salir del módulo
  - [x] Textos con «1 filas», «1 valores atípicos», marcas repetidas en la calculadora y valores p mostrados como 0,0000
  - [x] La compilación de la interfaz termina sin avisos

## Etapa 1: supervivencia

- [x] Regresión de Cox: covariables numéricas y categóricas, interacciones, estratos, empates de Efron y Breslow, formato inicio-fin
- [x] Contrastes de Wald, razón de verosimilitudes y puntuación, concordancia y AIC
- [x] Riesgos proporcionales con residuos de Schoenfeld, por variable y global, y sugerencias cuando falla
- [x] Residuos de martingala y de desviación, influencia, supervivencia basal, curvas para perfiles y gráfico de bosque
- [x] Avisos de pocos eventos por variable, separación y falta de convergencia
- [x] Regresión de datos de vida: Weibull, exponencial, lognormal y log-logística con censura por la derecha, por la izquierda y por intervalo
- [x] Factores de aceleración, Arrhenius, potencia inversa, percentiles de vida, probabilidad de los residuos y comparación de distribuciones
- [x] Muestras sintéticas de supervivencia

## Etapa 2: contrastes que faltan

- [x] Friedman con W de Kendall y comparaciones por parejas
- [x] McNemar exacto y asintótico, y Q de Cochran
- [x] Dunnett en el ANOVA de uno y de varios factores
- [x] Kappa de Cohen simple y ponderada, y kappa de Fleiss
- [x] Alfa de Cronbach
- [x] Grubbs y ESD generalizado
- [x] Muestra sintética con medidas repetidas, evaluadores, una escala y dos valores anómalos

## Cierre

- [x] README en inglés y capturas de lo nuevo
- [x] Repaso en la interfaz de los análisis nuevos en español e inglés, con tablas hechas a mano, formato largo e informes en Word

# Versión 0.2.0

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

- [x] 1. Diseño factorial completo con órdenes aleatorios y comprobación de balance
- [x] 2. Descriptiva con estadísticos a elegir
- [x] 3. Histograma con caja y papel probabilístico normal
- [x] 4. Ajuste de 21 familias de distribuciones
- [x] 5. Intervalos para media, varianza y desviación con la fórmula sustituida
- [x] 6. Calculadora de distribuciones
- [x] 7. ANOVA multifactorial con sumas de cuadrados tipo III
- [x] 8. Simplificación automática
- [x] 9. Medias, intervalos LSD e interacciones
- [x] 10. Residuos, anómalos y transformaciones
- [x] 11. Homocedasticidad
- [x] 12. Condiciones óptimas
- [x] 13. Análisis por mitades
- [x] 14. Regresión con selección de variables y óptimo cuadrático
- [x] 15. Comparador de modelos
- [x] Muestra `experimento_monedas` y prueba de los puntos 1 a 15

## Etapa 4: informes

- [x] Portada, encabezado, números de página e imágenes
- [x] Numeración automática editable de tablas y figuras
- [x] Exportar a Word
- [x] Copiar tablas y gráficos
- [x] Contador de palabras
- [x] Editar gráficos

## Etapa 5: análisis de negocio

- [x] Tablas dinámicas
- [x] Constructor libre de gráficos
- [x] Buscar objetivo y tablas de sensibilidad

## Etapa 6: resto de funciones

- [x] 1. Comparaciones y tabulación: contrastes de una y dos muestras (t, signos, rangos, varianzas), proporciones, tablas de frecuencias y cruzadas
- [x] 2. Modelos: 27 curvas simples, polinomial, no lineal, robusta, Poisson, probit, todos los subconjuntos y modelo lineal general (ANCOVA, anidados, medidas repetidas y componentes de la varianza)
- [x] 3. Calidad (módulo propio): cartas X̄-R, X̄-S, I-MR, p, np, c, u, EWMA, CUSUM y T² con reglas de Western Electric y Nelson, capacidad (Cp, Cpk, Pp, Ppk, Cpm, PPM), estudio R&R y muestreo de aceptación
- [x] 4. Diseño de experimentos: fraccionarios, cribado (Plackett-Burman), central compuesto, Box-Behnken, mezclas, Taguchi y D-óptimo, con superficie de respuesta y deseabilidad
- [x] 5. Fiabilidad: Weibull de 2 y 3 parámetros, exponencial, lognormal y log-logística con censura, Kaplan-Meier, log-rank, MTBF y percentiles de vida
- [x] 6. Multivariante: análisis factorial, discriminante, correspondencias (simple y múltiple), correlación canónica y PLS
- [x] 7. Series y econometría: paseo aleatorio, tendencia, medias móviles, Holt, Holt-Winters y comparación automática de 13 modelos; White, Breusch-Godfrey, RESET, CUSUM, Chow, Granger, cointegración (Engle-Granger y Johansen) y VAR
- [x] 8. Tamaño de muestra y potencia: observaciones, potencia o efecto mínimo para medias, ANOVA, proporciones, tasas, desviaciones típicas, correlación y regresión, y tamaño para un margen de error con población finita

## Cierre

- [x] Funciones nuevas en el servidor MCP, con pruebas: catálogo y ejecución de los 63 análisis, creación y edición de tablas, diseños de experimentos y columnas de resultados
- [x] README y capturas actualizados
