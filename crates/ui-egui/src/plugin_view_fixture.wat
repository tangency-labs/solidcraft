;; Original test component. `fit` passes its parameters to solid.box, then calls view.home and
;; view.fit (the last view command wins). `home` inserts a box and calls view.home. `edit` inserts a box
;; farther away and calls no view command. `place` makes a component with a box in it and moves
;; the component 100 mm along X. `move` only moves an existing component.
;; `both` moves the existing component and makes a box. `glass` makes a box named Stock around
;; the origin corner and gives it an amber look at 35% opacity. Any other entry calls view.home
;; and then traps.
(component
  (type $ty-PLUGIN_PACKAGE/types@PLUGIN_VERSION (;0;)
    (instance
      (type (;0;) string)
      (export (;1;) "json" (type (eq 0)))
      (type $command-failure (record (field "command" string) (field "reason" string)))
      (export "command-failure" (type $command-failure-export (eq $command-failure)))
      (type $field-failure (record (field "field" string) (field "reason" string)))
      (export "field-failure" (type $field-failure-export (eq $field-failure)))
      (type $plugin-error (variant (case "permission-denied" string) (case "command-failed" $command-failure-export) (case "limit-exceeded" string) (case "invalid-manifest" $field-failure-export) (case "invalid-input" $field-failure-export) (case "trap" string) (case "cancelled") (case "unsupported" string)))
      (export "plugin-error" (type (eq $plugin-error)))
    )
  )
  (import "PLUGIN_PACKAGE/types@PLUGIN_VERSION" (instance $PLUGIN_PACKAGE/types@PLUGIN_VERSION (;0;) (type $ty-PLUGIN_PACKAGE/types@PLUGIN_VERSION)))
  (alias export $PLUGIN_PACKAGE/types@PLUGIN_VERSION "json" (type $json (;1;)))
  (alias export $PLUGIN_PACKAGE/types@PLUGIN_VERSION "plugin-error" (type $plugin-error (;2;)))
  (type $ty-PLUGIN_PACKAGE/commands@PLUGIN_VERSION (;3;)
    (instance
      (alias outer 1 $json (type (;0;)))
      (export (;1;) "json" (type (eq 0)))
      (alias outer 1 $plugin-error (type (;2;)))
      (export (;3;) "plugin-error" (type (eq 2)))
      (type (;4;) (result 1 (error 3)))
      (type (;5;) (func (param "command" string) (param "args" 1) (result 4)))
      (export (;0;) "run" (func (type 5)))
    )
  )
  (import "PLUGIN_PACKAGE/commands@PLUGIN_VERSION" (instance $PLUGIN_PACKAGE/commands@PLUGIN_VERSION (;1;) (type $ty-PLUGIN_PACKAGE/commands@PLUGIN_VERSION)))
  (core module $main (;0;)
    (type (;0;) (func (param i32 i32 i32 i32 i32)))
    (type (;1;) (func (param i32 i32 i32 i32) (result i32)))
    (type (;2;) (func))
    (import "PLUGIN_PACKAGE/commands@PLUGIN_VERSION" "run" (func $run (;0;) (type 0)))
    (memory (;0;) 1)
    (table 1 funcref)
    (global $heap (;0;) (mut i32) i32.const 4096)
    (export "memory" (memory 0))
    (export "cabi_realloc" (func $realloc))
    (export "PLUGIN_PACKAGE/entry@PLUGIN_VERSION#execute" (func $execute))
    (func $realloc (;1;) (type 1) (param i32 i32 i32 i32) (result i32)
      (local $at i32)
      global.get $heap
      local.tee $at
      local.get 3
      i32.add
      i32.const 7
      i32.add
      i32.const -8
      i32.and
      global.set $heap
      local.get $at
    )
    (func $box_origin (;2;) (type 2)
      i32.const 512
      i32.const 9
      i32.const 1024
      i32.const 76
      i32.const 0
      call $run
    )
    (func $box_far (;3;) (type 2)
      i32.const 512
      i32.const 9
      i32.const 1200
      i32.const 77
      i32.const 0
      call $run
    )
    (func $home (;4;) (type 2)
      i32.const 640
      i32.const 9
      i32.const 1400
      i32.const 2
      i32.const 0
      call $run
    )
    (func $fit (type 2)
      i32.const 660
      i32.const 8
      i32.const 1400
      i32.const 2
      i32.const 0
      call $run
    )
    (func $place (;5;) (type 2)
      i32.const 700
      i32.const 16
      i32.const 1500
      i32.const 32
      i32.const 0
      call $run
      call $box_origin
      i32.const 760
      i32.const 15
      i32.const 1600
      i32.const 45
      i32.const 0
      call $run
    )
    (func $move (type 2)
      i32.const 760
      i32.const 15
      i32.const 1600
      i32.const 45
      i32.const 0
      call $run
    )
    (func $sketch_far (type 2)
      i32.const 1800
      i32.const 13
      i32.const 2000
      i32.const 14
      i32.const 0
      call $run
      i32.const 1830
      i32.const 26
      i32.const 2040
      i32.const 29
      i32.const 0
      call $run
      i32.const 1870
      i32.const 13
      i32.const 1400
      i32.const 2
      i32.const 0
      call $run
    )
    (func $stock (type 2)
      i32.const 512
      i32.const 9
      i32.const 2400
      i32.const 99
      i32.const 0
      call $run
      i32.const 2360
      i32.const 17
      i32.const 2520
      i32.const 53
      i32.const 0
      call $run
    )
    (func $execute (;6;) (type 1) (param i32 i32 i32 i32) (result i32)
      (local i32)
      ;; Glass: see-through stock around the design's part.
      local.get 0
      i32.load8_u
      i32.const 103
      i32.eq
      if
        call $stock
        i32.const 0
        return
      end
      ;; A consumed sketch's construction line must not widen Fit's extruded rectangle.
      local.get 0
      i32.load8_u
      i32.const 99
      i32.eq
      if
        i32.const 1800
        i32.const 13
        i32.const 2000
        i32.const 14
        i32.const 0
        call $run
        i32.const 1830
        i32.const 26
        i32.const 2200
        i32.const 25
        i32.const 0
        call $run
        i32.const 1900
        i32.const 11
        i32.const 2250
        i32.const 50
        i32.const 0
        call $run
        i32.const 1870
        i32.const 13
        i32.const 1400
        i32.const 2
        i32.const 0
        call $run
        i32.const 1920
        i32.const 13
        i32.const 2300
        i32.const 15
        i32.const 0
        call $run
        call $fit
        i32.const 0
        return
      end
      ;; Sketch/Fit and empty/Home entries switch to a solid when their sole field is true.
      local.get 0
      i32.load8_u
      i32.const 115
      i32.eq
      local.get 0
      i32.load8_u
      i32.const 122
      i32.eq
      i32.or
      if
        local.get 2
        i32.const 9
        i32.add
        i32.load8_u
        i32.const 116
        i32.eq
        if
          call $box_far
        else
          local.get 0
          i32.load8_u
          i32.const 115
          i32.eq
          if
            call $sketch_far
          end
        end
        local.get 0
        i32.load8_u
        i32.const 115
        i32.eq
        if
          call $fit
        else
          call $home
        end
        i32.const 0
        return
      end
      local.get 1
      i32.const 3
      i32.eq
      if
        i32.const 512
        i32.const 9
        local.get 2
        local.get 3
        i32.const 0
        call $run
        call $home
        call $fit
        i32.const 0
        return
      end
      local.get 0
      i32.load8_u
      local.tee 4
      i32.const 104
      i32.eq
      if
        call $box_origin
        call $home
      else
        local.get 4
        i32.const 101
        i32.eq
        if
          call $box_far
        else
          local.get 4
          i32.const 112
          i32.eq
          if
            call $place
          else
            local.get 4
            i32.const 109
            i32.eq
            if
              call $move
            else
              local.get 4
              i32.const 98
              i32.eq
              if
                call $move
                call $box_far
              else
                call $home
                unreachable
              end
            end
          end
        end
      end
      i32.const 0
    )
    (data (;0;) (i32.const 512) "solid.box")
    (data (;1;) (i32.const 640) "view.home")
    (data (i32.const 660) "view.fit")
    (data (;2;) (i32.const 1024) "{\22length\22:10,\22width\22:10,\22height\22:10,\22corner\22:[0,0,0],\22operation\22:\22new_body\22}")
    (data (;3;) (i32.const 1200) "{\22length\22:10,\22width\22:10,\22height\22:10,\22corner\22:[20,0,0],\22operation\22:\22new_body\22}")
    (data (;4;) (i32.const 1400) "{}")
    (data (;5;) (i32.const 700) "component.create")
    (data (;6;) (i32.const 760) "occurrence.move")
    (data (;7;) (i32.const 1500) "{\22name\22:\22Part\22,\22grounded\22:false}")
    (data (;8;) (i32.const 1600) "{\22occurrence\22:\22Part:1\22,\22translate\22:[100,0,0]}")
    (data (i32.const 1800) "sketch.create")
    (data (i32.const 1830) "sketch.rectangle.two_point")
    (data (i32.const 1870) "sketch.finish")
    (data (i32.const 2000) "{\22plane\22:\22XY\22}")
    (data (i32.const 2040) "{\22p0\22:[100,20],\22p1\22:[120,30]}")
    (data (i32.const 1900) "sketch.line")
    (data (i32.const 1920) "solid.extrude")
    (data (i32.const 2200) "{\22p0\22:[0,0],\22p1\22:[10,10]}")
    (data (i32.const 2250) "{\22points\22:[[100,20],[120,30]],\22construction\22:true}")
    (data (i32.const 2300) "{\22distance\22:10}")
    (data (i32.const 2360) "appearance.assign")
    (data (i32.const 2400) "{\22body_name\22:\22Stock\22,\22corner\22:[-3,-3,-3],\22length\22:36,\22width\22:26,\22height\22:16,\22operation\22:\22new_body\22}")
    (data (i32.const 2520) "{\22bodies\22:[\22Stock\22],\22color\22:\22#f59e0b\22,\22opacity\22:0.35}")
    (@producers
      (processed-by "wit-component" "0.254.0")
    )
  )
  (core module $wit-component-shim-module (;1;)
    (type (;0;) (func (param i32 i32 i32 i32 i32)))
    (table (;0;) 1 1 funcref)
    (export "0" (func 0))
    (export "$imports" (table 0))
    (func (;0;) (type 0) (param i32 i32 i32 i32 i32)
      local.get 0
      local.get 1
      local.get 2
      local.get 3
      local.get 4
      i32.const 0
      call_indirect (type 0)
    )
    (@producers
      (processed-by "wit-component" "0.254.0")
    )
  )
  (core module $wit-component-fixup (;2;)
    (type (;0;) (func (param i32 i32 i32 i32 i32)))
    (import "" "0" (func (;0;) (type 0)))
    (import "" "$imports" (table (;0;) 1 1 funcref))
    (elem (;0;) (i32.const 0) func 0)
    (@producers
      (processed-by "wit-component" "0.254.0")
    )
  )
  (core instance $wit-component-shim-instance (;0;) (instantiate $wit-component-shim-module))
  (alias export $PLUGIN_PACKAGE/types@PLUGIN_VERSION "json" (type $"#type4 json" (@name "json") (;4;)))
  (alias export $PLUGIN_PACKAGE/types@PLUGIN_VERSION "plugin-error" (type $"#type5 plugin-error" (@name "plugin-error") (;5;)))
  (alias core export $wit-component-shim-instance "0" (core func $indirect-PLUGIN_PACKAGE/commands@PLUGIN_VERSION-run (;0;)))
  (core instance $PLUGIN_PACKAGE/commands@PLUGIN_VERSION (;1;)
    (export "run" (func $indirect-PLUGIN_PACKAGE/commands@PLUGIN_VERSION-run))
  )
  (core instance $main (;2;) (instantiate $main
      (with "PLUGIN_PACKAGE/commands@PLUGIN_VERSION" (instance $PLUGIN_PACKAGE/commands@PLUGIN_VERSION))
    )
  )
  (alias core export $main "memory" (core memory $memory (;0;)))
  (alias core export $wit-component-shim-instance "$imports" (core table $"shim table" (;0;)))
  (alias export $PLUGIN_PACKAGE/commands@PLUGIN_VERSION "run" (func $run (;0;)))
  (alias core export $main "cabi_realloc" (core func $realloc (;1;)))
  (core func $"#core-func2 indirect-PLUGIN_PACKAGE/commands@PLUGIN_VERSION-run" (@name "indirect-PLUGIN_PACKAGE/commands@PLUGIN_VERSION-run") (;2;) (canon lower (func $run) (memory $memory) (realloc $realloc) string-encoding=utf8))
  (core instance $fixup-args (;3;)
    (export "$imports" (table $"shim table"))
    (export "0" (func $"#core-func2 indirect-PLUGIN_PACKAGE/commands@PLUGIN_VERSION-run"))
  )
  (core instance $fixup (;4;) (instantiate $wit-component-fixup
      (with "" (instance $fixup-args))
    )
  )
  (type (;6;) (result $"#type4 json" (error $"#type5 plugin-error")))
  (type (;7;) (func (param "entry" string) (param "params" $"#type4 json") (result 6)))
  (alias core export $main "PLUGIN_PACKAGE/entry@PLUGIN_VERSION#execute" (core func $PLUGIN_PACKAGE/entry@PLUGIN_VERSION#execute (;3;)))
  (func $execute (;1;) (type 7) (canon lift (core func $PLUGIN_PACKAGE/entry@PLUGIN_VERSION#execute) (memory $memory) (realloc $realloc) string-encoding=utf8))
  (instance $command
    (export "json" (type $json))
    (export "plugin-error" (type $plugin-error))
    (export "execute" (func $execute)))
  (export "PLUGIN_PACKAGE/entry@PLUGIN_VERSION" (instance $command))
)
