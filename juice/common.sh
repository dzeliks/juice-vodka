# juice-vodka: shared setup for play.sh and sweep.sh (sourced)
juice_die() { printf 'juice: %s\n' "$*" >&2; exit 1; }

# juice_setup <series-s|series-x> [title]
juice_setup() {
    here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
    root=$(dirname -- "$here")
    set -a
    . "$here/juice.env"
    [[ -f $here/local.env ]] && . "$here/local.env"
    set +a
    [[ -n ${2:-} ]] && JUICE_TITLE=$2
    [[ -n ${JUICE_TITLE:-} ]] || juice_die 'set JUICE_TITLE in juice/local.env or pass the title folder'
    [[ -e $JUICE_TITLE ]] || juice_die "no title at $JUICE_TITLE"

    JUICE_CONSOLE=$1
    case $JUICE_CONSOLE in
        series-s) export LARP_UPSCALER_SCALE=${LARP_UPSCALER_SCALE:-1.0} ;;  # 1280x720 -> 1920x1080
        series-x) export LARP_UPSCALER_SCALE=${LARP_UPSCALER_SCALE:-0.5} ;;  # 1920x1088 -> 3840x2160
        *) juice_die "preset is series-s or series-x, not $JUICE_CONSOLE" ;;
    esac

    # own prefix, saves and caches, apart from any other vodka install
    JUICE_HOME=${JUICE_HOME:-${XDG_DATA_HOME:-$HOME/.local/share}/juice-vodka}
    mkdir -p "$JUICE_HOME"
    export WINEPREFIX=${WINEPREFIX:-$JUICE_HOME/prefix}
    export LARP_LINUX_DATA=${LARP_LINUX_DATA:-$JUICE_HOME/data}
    export LARP_LINUX_CACHE=${LARP_LINUX_CACHE:-$JUICE_HOME/cache}
    export MESA_SHADER_CACHE_DIR=${MESA_SHADER_CACHE_DIR:-$JUICE_HOME/mesa}
    # fsr dlls (amd_fidelityfx_*_dx12.dll): juice home first, then where vodka's run.sh looks
    [[ -v LARP_FSR_PATH || ! -f $JUICE_HOME/fsr/amd_fidelityfx_loader_dx12.dll ]] || export LARP_FSR_PATH=$JUICE_HOME/fsr

    juice_clouds
}

# the title's original cloud shader: the replacement pack without vodka's cloud rewrite
# (0908c3a85098c08c). JUICE_CLOUDS=vodka keeps the rewrite.
juice_clouds() {
    [[ ${JUICE_CLOUDS:-original} == vodka || -n ${LARP_SHADER_REPLACE:-} ]] && return
    local src=$root/shader-replace dst=$JUICE_HOME/shader-replace
    [[ -d $src ]] || src=$root/target/shader-replace
    [[ -d $src ]] || juice_die 'no shader-replace folder: build first (bash linux/build.sh)'
    if [[ ! -f $dst/.from || $src -nt $dst/.from || $(cat "$dst/.from") != "$src" ]]; then
        rm -rf "$dst.new"; mkdir -p "$dst.new"
        cp -a --reflink=auto "$src"/. "$dst.new"/
        rm -f "$dst.new"/0908c3a85098c08c.*
        printf '%s' "$src" > "$dst.new/.from"
        rm -rf "$dst"; mv "$dst.new" "$dst"
    fi
    export LARP_SHADER_REPLACE=$dst
}
