# README for testfiles

## sasc

This folder contains object files, libraries and an executable created with SAS/C 6.50 commands:

    sc main.c
    sc hello12.c
    sc func12.c
    oml -s -x hellofunc.lib add hello12.o func12.o
    slink from lib:c.o main.o to main lib lib:sc.lib lib:amiga.lib hellofunc.lib
    oml -s -x hello12.lib add hello12.o
    oml -s -x func12.lib add func12.o
    # this is not SAS/C
    mulink FROM=main to=main_overlay VERBOSE

It also contains files joined from object files and lib files:

 - `joined-lib-lib.lib`: concatenated `hello12.lib` and `func12.lib`
 - `joined-lib-obj.lib`: concatenated `hello12.lib` and `func12.o`
 - `joined-obj-lib.lib`: concatenated `hello12.o` and `func12.lib`
 - `joined-obj-obj.lib`: concatenated `hello12.o` and `func12.o`

## stormc

This folder contains object files and executable created with Storm C commands:

    stormc main.c
    stormc hello12.c
    stormc func12.c
    stormlink main.o hello12.o func12.o to main
