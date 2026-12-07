# tty-fx

Консольный ASCII-плеер на Rust для видео, гифок, картинок, встроенных анимаций и караоке-субтитров играющей песни (`echotype`).

По умолчанию цвет подстраивается под терминал и системную тему: truecolor, 256 цветов, 16 цветов ANSI или ч/б при `NO_COLOR`. В `echotype` без флага `-t` используются родные цвета терминала. Классический ч/б ASCII включается флагом `--mono`.

## Использование

```sh
tty-fx clip.mp4                  # видео в терминале
tty-fx https://.../video.mp4     # видео, гифка или картинка по прямой ссылке
tty-fx --mono clip.mp4           # видео в классическом ч/б ASCII
tty-fx -m blocks dance.gif       # гифка полублоками
tty-fx fire                      # встроенный огонь
tty-fx donut -t amber            # 3D-пончик с янтарной палитрой
tty-fx plasma -g "#ff2200,#ffee00"
tty-fx audio                     # аудиовизуализатор в стиле cava (алиасы: cava, viz)
tty-fx clock                     # крупные часы с датой (поддерживает -t и -g)
tty-fx echotype                  # караоке-субтитры текущей песни
tty-fx echotype song.lrc         # локальный файл субтитров
echo "привет" | tty-fx echotype  # эффект печатной машинки
tty-fx text decrypt "HELLO" -g "#ff0080,#00ffff"
tty-fx text beams "tty-fx" -t catppuccin
cat banner.txt | tty-fx text rain -t phosphor
tty-fx --list                    # список сцен, тем и текстовых эффектов
tty-fx --init-config             # создать ~/.config/tty-fx/config.toml
```

Встроенные сцены: `fire`, `plasma`, `waves`, `rain`, `snow`, `matrix`, `stars`, `donut`, `cube`.

Текстовые эффекты (`tty-fx text [эффект] "текст"`): `decrypt`, `beams`, `rain`, `matrix`, `scatter`, `slide`, `waves`, `burn`, `type`. По умолчанию крутятся в цикле и сами рисуют короткий текст крупным TTF-шрифтом через Брайль, а многострочный ASCII-арт оставляют как есть (`--once` проигрывает один раз, `--raw` оставляет обычные символы, `--big` принудительно включает крупный шрифт).

Темы: `gruvbox`, `catppuccin`, `nord`, `amber`, `phosphor`, `fire`, `ocean`.

## Клавиши

- `q`, `Esc`, `Ctrl+C`: выход
- `Space`: пауза
- `c`: цвет или ч/б
- `m`: смена символов (`ascii`, `dense`, `blocks`, `braille`) или стиля полос в `audio` (`dots`, `thin`, `mirror`, `blocks`)
- `i`: инверсия яркости
- `Left`, `Right`, `1`..`9`: переключение встроенных сцен и текстовых эффектов
- `b`, `r`: крупный шрифт и перезапуск в режиме `text`
- `s`, `d`, `f`, `b`: секунды, дата, формат 12/24ч и мигание двоеточия в `clock`
- `+`, `-`: сдвиг тайминга субтитров в `echotype` (0.25 с) или чувствительность в `audio`

## Зависимости

Картинки, гифки, встроенные сцены и `echotype` (D-Bus MPRIS2 и загрузка текстов) работают автономно внутри одного бинарника, без `playerctl` и `curl`.

Для видео (`mp4`, `webm`, `mkv`) используется системный `ffmpeg` (в `PKGBUILD` указан в `depends`, поэтому ставится автоматически вместе с пакетом).

## Установка

Из исходников (ставит бинарник и русскую с английской страницы `man`):

```sh
./install.sh
```

В домашний каталог без `sudo`:

```sh
PREFIX="$HOME/.local" ./install.sh
```

Для Arch Linux в репозитории лежит готовый `PKGBUILD` (достаточно подставить ссылку на свой GitHub-релиз и пересчитать `sha256sums`).

Справка после установки:

```sh
man tty-fx
LANG=en_US.UTF-8 man tty-fx
```
