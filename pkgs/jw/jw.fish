function jw --description 'Claude sessions in their own jj clones'
    switch "$argv[1]"
        case cd c review
            set -l dir (command jw $argv)
            or return
            if test (count $dir) -eq 1 -a -d "$dir"
                cd $dir
            else if test -n "$dir"
                printf '%s\n' $dir
            end
        case '*'
            command jw $argv
    end
end
