function bcd() {
    local result
    result=$(bookmark-cd "$@" 2>&1)
    if [ "cd " = "${result:0:3}" ]; then
        cd -- "${result:3}"
    else
        echo "$result"
    fi
}
