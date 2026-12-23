;; Original hook code for the dialog fixtures: copies the hook's JSON input (at local 2, local 3
;; bytes long) into a text of the prepared reply, with ' for ", and closes the reply's JSON.
(local $at i32) (local $byte i32)
block $done
  loop $copy
    local.get $at local.get 3 i32.ge_u br_if $done
    local.get 2 local.get $at i32.add i32.load8_u local.set $byte
    local.get $byte i32.const 34 i32.eq
    if
      i32.const 39 local.set $byte
    end
    i32.const __ECHO_AT__ local.get $at i32.add local.get $byte i32.store8
    local.get $at i32.const 1 i32.add local.set $at
    br $copy
  end
end
i32.const __ECHO_AT__ local.get 3 i32.add i32.const __ECHO_END__ i32.store
