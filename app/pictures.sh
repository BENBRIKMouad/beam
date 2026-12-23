# Takes a picture of every screen, from the main folder: app/pictures.sh [folder]. They show made-up data, never the real desktop.
out=${1:-target/pictures}; mkdir -p "$out"; app=target/release/beam-app.exe
shot() { SLINT_SCALE_FACTOR=$3 $app --demo $1 $2 --picture "$out/$1${2:+-light}-$3x.png" || echo "failed: $1 $2 $3"; }
export -f shot; export out app
for s in $($app --demo list); do for t in "" --light; do for k in 1 2; do printf '%s\0%s\0%s\0' "$s" "$t" "$k"; done; done; done | xargs -0 -n3 -P6 bash -c 'shot "$@"' _
ls "$out" | wc -l
