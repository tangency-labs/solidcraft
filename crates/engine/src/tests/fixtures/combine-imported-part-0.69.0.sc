{
  "format": "solidcraft/98",
  "name": "edges-off-their-faces",
  "units": "mm",
  "params": [],
  "features": [
    {
      "id": 3,
      "name": "Part",
      "suppressed": false,
      "body_names": [
        "Part"
      ],
      "component": 1,
      "made_component": 1,
      "type": "import",
      "file": "edges-off-their-faces.step",
      "step": "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('p','2026-01-01T00:00:00',(''),(''),'','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n#1=CARTESIAN_POINT('',(0.,0.,0.));\n#2=VERTEX_POINT('',#1);\n#3=CARTESIAN_POINT('',(4.177784,19.558786,0.));\n#4=VERTEX_POINT('',#3);\n#5=CARTESIAN_POINT('',(-3.773758,21.257247,0.));\n#6=VERTEX_POINT('',#5);\n#7=CARTESIAN_POINT('',(-7.951541,1.69846,0.));\n#8=VERTEX_POINT('',#7);\n#9=CARTESIAN_POINT('',(0.,0.,14.9434));\n#10=VERTEX_POINT('',#9);\n#11=CARTESIAN_POINT('',(4.177784,19.558786,14.9434));\n#12=VERTEX_POINT('',#11);\n#13=CARTESIAN_POINT('',(-3.773758,21.257247,14.9434));\n#14=VERTEX_POINT('',#13);\n#15=CARTESIAN_POINT('',(-7.951541,1.69846,14.9434));\n#16=VERTEX_POINT('',#15);\n#17=CARTESIAN_POINT('',(0.,0.,0.));\n#18=DIRECTION('',(0.208889202887,0.977939313515,0.));\n#19=VECTOR('',#18,1.);\n#20=LINE('',#17,#19);\n#21=EDGE_CURVE('',#2,#4,#20,.T.);\n#22=CARTESIAN_POINT('',(4.177784,19.558786,0.));\n#23=CARTESIAN_POINT('',(0.202013,20.4080165,0.01638));\n#24=CARTESIAN_POINT('',(-3.773758,21.257247,0.));\n#25=B_SPLINE_CURVE_WITH_KNOTS('',2,(#22,#23,#24),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);\n#26=EDGE_CURVE('',#4,#6,#25,.T.);\n#27=CARTESIAN_POINT('',(-3.773758,21.257247,0.));\n#28=CARTESIAN_POINT('',(-5.8626495,11.4778535,0.01638));\n#29=CARTESIAN_POINT('',(-7.951541,1.69846,0.));\n#30=B_SPLINE_CURVE_WITH_KNOTS('',2,(#27,#28,#29),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);\n#31=EDGE_CURVE('',#6,#8,#30,.T.);\n#32=CARTESIAN_POINT('',(-7.951541,1.69846,0.));\n#33=CARTESIAN_POINT('',(-3.9757705,0.84923,0.01638));\n#34=CARTESIAN_POINT('',(0.,0.,0.));\n#35=B_SPLINE_CURVE_WITH_KNOTS('',2,(#32,#33,#34),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);\n#36=EDGE_CURVE('',#8,#2,#35,.T.);\n#37=CARTESIAN_POINT('',(0.,0.,14.9434));\n#38=CARTESIAN_POINT('',(2.088892,9.779393,14.92702));\n#39=CARTESIAN_POINT('',(4.177784,19.558786,14.9434));\n#40=B_SPLINE_CURVE_WITH_KNOTS('',2,(#37,#38,#39),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);\n#41=EDGE_CURVE('',#10,#12,#40,.T.);\n#42=CARTESIAN_POINT('',(4.177784,19.558786,14.9434));\n#43=CARTESIAN_POINT('',(0.202013,20.4080165,14.92702));\n#44=CARTESIAN_POINT('',(-3.773758,21.257247,14.9434));\n#45=B_SPLINE_CURVE_WITH_KNOTS('',2,(#42,#43,#44),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);\n#46=EDGE_CURVE('',#12,#14,#45,.T.);\n#47=CARTESIAN_POINT('',(-3.773758,21.257247,14.9434));\n#48=CARTESIAN_POINT('',(-5.8626495,11.4778535,14.92702));\n#49=CARTESIAN_POINT('',(-7.951541,1.69846,14.9434));\n#50=B_SPLINE_CURVE_WITH_KNOTS('',2,(#47,#48,#49),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);\n#51=EDGE_CURVE('',#14,#16,#50,.T.);\n#52=CARTESIAN_POINT('',(-7.951541,1.69846,14.9434));\n#53=CARTESIAN_POINT('',(-3.9757705,0.84923,14.92702));\n#54=CARTESIAN_POINT('',(0.,0.,14.9434));\n#55=B_SPLINE_CURVE_WITH_KNOTS('',2,(#52,#53,#54),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);\n#56=EDGE_CURVE('',#16,#10,#55,.T.);\n#57=CARTESIAN_POINT('',(0.,0.,0.));\n#58=DIRECTION('',(0.,0.,1.));\n#59=VECTOR('',#58,1.);\n#60=LINE('',#57,#59);\n#61=EDGE_CURVE('',#2,#10,#60,.T.);\n#62=CARTESIAN_POINT('',(4.177784,19.558786,0.));\n#63=DIRECTION('',(0.,0.,1.));\n#64=VECTOR('',#63,1.);\n#65=LINE('',#62,#64);\n#66=EDGE_CURVE('',#4,#12,#65,.T.);\n#67=CARTESIAN_POINT('',(-3.773758,21.257247,0.));\n#68=DIRECTION('',(0.,0.,1.));\n#69=VECTOR('',#68,1.);\n#70=LINE('',#67,#69);\n#71=EDGE_CURVE('',#6,#14,#70,.T.);\n#72=CARTESIAN_POINT('',(-7.951541,1.69846,0.));\n#73=DIRECTION('',(0.,0.,1.));\n#74=VECTOR('',#73,1.);\n#75=LINE('',#72,#74);\n#76=EDGE_CURVE('',#8,#16,#75,.T.);\n#77=ORIENTED_EDGE('',*,*,#36,.F.);\n#78=ORIENTED_EDGE('',*,*,#31,.F.);\n#79=ORIENTED_EDGE('',*,*,#26,.F.);\n#80=ORIENTED_EDGE('',*,*,#21,.F.);\n#81=EDGE_LOOP('',(#77,#78,#79,#80));\n#82=FACE_OUTER_BOUND('',#81,.T.);\n#83=CARTESIAN_POINT('',(0.,0.,0.));\n#84=DIRECTION('',(0.,0.,-1.));\n#85=DIRECTION('',(1.,0.,0.));\n#86=AXIS2_PLACEMENT_3D('',#83,#84,#85);\n#87=PLANE('',#86);\n#88=ADVANCED_FACE('',(#82),#87,.T.);\n#89=ORIENTED_EDGE('',*,*,#41,.T.);\n#90=ORIENTED_EDGE('',*,*,#46,.T.);\n#91=ORIENTED_EDGE('',*,*,#51,.T.);\n#92=ORIENTED_EDGE('',*,*,#56,.T.);\n#93=EDGE_LOOP('',(#89,#90,#91,#92));\n#94=FACE_OUTER_BOUND('',#93,.T.);\n#95=CARTESIAN_POINT('',(0.,0.,14.9434));\n#96=DIRECTION('',(0.,0.,1.));\n#97=DIRECTION('',(1.,0.,0.));\n#98=AXIS2_PLACEMENT_3D('',#95,#96,#97);\n#99=PLANE('',#98);\n#100=ADVANCED_FACE('',(#94),#99,.T.);\n#101=ORIENTED_EDGE('',*,*,#21,.T.);\n#102=ORIENTED_EDGE('',*,*,#66,.T.);\n#103=ORIENTED_EDGE('',*,*,#41,.F.);\n#104=ORIENTED_EDGE('',*,*,#61,.F.);\n#105=EDGE_LOOP('',(#101,#102,#103,#104));\n#106=FACE_OUTER_BOUND('',#105,.T.);\n#107=CARTESIAN_POINT('',(0.,0.,0.));\n#108=DIRECTION('',(0.977939313515,-0.208889202887,0.));\n#109=DIRECTION('',(0.208889202887,0.977939313515,0.));\n#110=AXIS2_PLACEMENT_3D('',#107,#108,#109);\n#111=PLANE('',#110);\n#112=ADVANCED_FACE('',(#106),#111,.T.);\n#113=ORIENTED_EDGE('',*,*,#26,.T.);\n#114=ORIENTED_EDGE('',*,*,#71,.T.);\n#115=ORIENTED_EDGE('',*,*,#46,.F.);\n#116=ORIENTED_EDGE('',*,*,#66,.F.);\n#117=EDGE_LOOP('',(#113,#114,#115,#116));\n#118=FACE_OUTER_BOUND('',#117,.T.);\n#119=CARTESIAN_POINT('',(4.177784,19.558786,0.));\n#120=DIRECTION('',(0.20888926474,0.977939300303,0.));\n#121=DIRECTION('',(-0.977939300303,0.20888926474,0.));\n#122=AXIS2_PLACEMENT_3D('',#119,#120,#121);\n#123=PLANE('',#122);\n#124=ADVANCED_FACE('',(#118),#123,.T.);\n#125=ORIENTED_EDGE('',*,*,#31,.T.);\n#126=ORIENTED_EDGE('',*,*,#76,.T.);\n#127=ORIENTED_EDGE('',*,*,#51,.F.);\n#128=ORIENTED_EDGE('',*,*,#71,.F.);\n#129=EDGE_LOOP('',(#125,#126,#127,#128));\n#130=FACE_OUTER_BOUND('',#129,.T.);\n#131=CARTESIAN_POINT('',(-3.773758,21.257247,0.));\n#132=DIRECTION('',(-0.97793932591,0.208889144854,0.));\n#133=DIRECTION('',(-0.208889144854,-0.97793932591,0.));\n#134=AXIS2_PLACEMENT_3D('',#131,#132,#133);\n#135=PLANE('',#134);\n#136=ADVANCED_FACE('',(#130),#135,.T.);\n#137=ORIENTED_EDGE('',*,*,#36,.T.);\n#138=ORIENTED_EDGE('',*,*,#61,.T.);\n#139=ORIENTED_EDGE('',*,*,#56,.F.);\n#140=ORIENTED_EDGE('',*,*,#76,.F.);\n#141=EDGE_LOOP('',(#137,#138,#139,#140));\n#142=FACE_OUTER_BOUND('',#141,.T.);\n#143=CARTESIAN_POINT('',(-7.951541,1.69846,0.));\n#144=DIRECTION('',(-0.208889172243,-0.97793932006,0.));\n#145=DIRECTION('',(0.97793932006,-0.208889172243,0.));\n#146=AXIS2_PLACEMENT_3D('',#143,#144,#145);\n#147=PLANE('',#146);\n#148=ADVANCED_FACE('',(#142),#147,.T.);\n#149=CLOSED_SHELL('',(#88,#100,#112,#124,#136,#148));\n#150=MANIFOLD_SOLID_BREP('Part',#149);\n#151=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n#152=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n#153=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());\n#154=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.0001),#151,'distance_accuracy_value','');\n#155=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#154))GLOBAL_UNIT_ASSIGNED_CONTEXT((#151,#152,#153))REPRESENTATION_CONTEXT('',''));\n#156=CARTESIAN_POINT('',(0.,0.,0.));\n#157=DIRECTION('',(0.,0.,1.));\n#158=DIRECTION('',(1.,0.,0.));\n#159=AXIS2_PLACEMENT_3D('',#156,#157,#158);\n#160=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#159,#150),#155);\n#161=APPLICATION_CONTEXT('automotive design');\n#162=APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#161);\n#163=PRODUCT_CONTEXT('',#161,'mechanical');\n#164=PRODUCT('Part','Part','',(#163));\n#165=PRODUCT_DEFINITION_FORMATION('','',#164);\n#166=PRODUCT_DEFINITION_CONTEXT('part definition',#161,'design');\n#167=PRODUCT_DEFINITION('design','',#165,#166);\n#168=PRODUCT_DEFINITION_SHAPE('','',#167);\n#169=SHAPE_DEFINITION_REPRESENTATION(#168,#160);\nENDSEC;\nEND-ISO-10303-21;\n",
      "components": [
        {
          "name": "Part",
          "transform": [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0]
          ],
          "metadata": {
            "part_number": "Part"
          },
          "bodies": [0],
          "items": [150]
        }
      ]
    },
    {
      "id": 4,
      "name": "Box1",
      "suppressed": false,
      "body_names": [
        "Tool"
      ],
      "requested_body_names": [
        "Tool"
      ],
      "param_names": [
        "d1",
        "d2",
        "d3"
      ],
      "component": 1,
      "type": "box",
      "corner": [-13.952, -6.0, -8.0],
      "length": "24.129",
      "width": "33.257",
      "height": "17.187",
      "operation": "new_body"
    },
    {
      "id": 5,
      "name": "Combine1",
      "suppressed": false,
      "component": 1,
      "type": "combine",
      "target": "Tool",
      "tools": [
        "Part"
      ],
      "operation": "intersect",
      "keep_tools": false
    }
  ],
  "next_id": 6,
  "components": [
    {
      "id": 1,
      "identification_color_index": 0,
      "name": "edges-off-their-faces",
      "parent": 0
    }
  ],
  "next_component_color_index": 1,
  "occurrences": [
    {
      "id": 2,
      "component": 1,
      "parent": 0,
      "name": "edges-off-their-faces:1",
      "transform": [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0]
      ],
      "grounded": true
    }
  ]
}