# Takes a picture of every screen, from the main folder: app/pictures.sh [folder]. They show made-up data, never the real desktop.
# For a few of them: target/release/beam-app.exe --language en,de --pictures <folder> home sharing
out=${1:-target/pictures}; app=target/release/beam-app.exe
for k in 1 2; do for t in "" --light; do
    SLINT_SCALE_FACTOR=$k $app $t --pictures "$out/${k}x" all & # one start for all of them
done; done
wait
ls "$out"/*x/*.png | wc -l
